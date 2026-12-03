use crate::appwindow::RnAppWindow;
use adw::prelude::*;
use gettextrs::gettext;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DropDown, EventControllerKey, Label, Orientation,
    PasswordEntry, PolicyType, Revealer, RevealerTransitionType, ScrolledWindow, Separator,
    StringList, TextView, ToggleButton, WrapMode, gdk, glib, glib::clone, subclass::prelude::*,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tracing::{debug, error};

const DEFAULT_MODELS: &[&str] = &[
    "nvidia/nemotron-3.5-super-vl:free",
    "nvidia/nemotron-3-super-120b-a12b:free",
    "google/gemini-2.5-flash",
    "google/gemini-2.5-pro",
    "google/gemma-3-27b-it:free",
    "anthropic/claude-sonnet-4",
    "openai/gpt-4o",
    "openai/gpt-4o-mini",
    "deepseek/deepseek-chat",
    "deepseek/deepseek-r1:free",
    "meta-llama/llama-3.3-70b-instruct:free",
    "qwen/qwen2.5-vl-72b-instruct:free",
    "mistralai/mistral-small-3.1-24b-instruct:free",
];

const MAX_TOOL_ROUNDS: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct AiChatConfig {
    #[serde(default)]
    pub(crate) api_key: String,
    #[serde(default = "default_model")]
    pub(crate) model: String,
    #[serde(default = "default_include_context")]
    pub(crate) include_context: bool,
}

fn default_model() -> String {
    DEFAULT_MODELS[0].to_string()
}

fn default_include_context() -> bool {
    true
}

impl Default for AiChatConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: default_model(),
            include_context: default_include_context(),
        }
    }
}

pub(crate) fn default_config_path() -> PathBuf {
    glib::user_config_dir().join("rnote").join("ai_chat.json")
}

pub(crate) fn load_config_from(path: &Path) -> AiChatConfig {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AiChatConfig::default(),
    }
}

pub(crate) fn save_config_to(path: &Path, cfg: &AiChatConfig) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(cfg)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(json.as_bytes())?;
    }
    #[cfg(not(unix))]
    {
        fs::write(path, json.as_bytes())?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenRouterModel {
    pub(crate) id: String,
    pub(crate) name: String,
}

pub(crate) fn parse_models_response(json_str: &str) -> anyhow::Result<Vec<OpenRouterModel>> {
    let val: serde_json::Value = serde_json::from_str(json_str)?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown OpenRouter API error");
        anyhow::bail!("{msg}");
    }
    let arr = val
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("Missing 'data' array in OpenRouter models response"))?;
    let mut models: Vec<OpenRouterModel> = arr
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(|v| v.as_str())?.to_string();
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            Some(OpenRouterModel { id, name })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ToolFunctionCall {
    pub(crate) name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub(crate) arguments: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OpenAiToolCall {
    pub(crate) id: String,
    pub(crate) function: ToolFunctionCall,
}

#[derive(Debug, Clone)]
pub(crate) struct ChatCompletionResponse {
    pub(crate) content: Option<String>,
    pub(crate) tool_calls: Vec<OpenAiToolCall>,
    pub(crate) raw_message: serde_json::Value,
}

pub(crate) fn parse_chat_completion_response(
    json_str: &str,
) -> anyhow::Result<ChatCompletionResponse> {
    let val: serde_json::Value = serde_json::from_str(json_str)?;
    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown OpenRouter API error");
        anyhow::bail!("{msg}");
    }
    let msg = val
        .get("choices")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("Missing choices[0].message in OpenRouter response"))?;

    let content = msg
        .get("content")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let tool_calls = match msg.get("tool_calls") {
        Some(tc) if !tc.is_null() => serde_json::from_value(tc.clone())?,
        _ => Vec::new(),
    };

    Ok(ChatCompletionResponse {
        content,
        tool_calls,
        raw_message: msg,
    })
}

struct CurlAuthConfigFile(std::path::PathBuf);

impl Drop for CurlAuthConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_curl_auth_config(api_key: &str) -> anyhow::Result<CurlAuthConfigFile> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("rnote_curl_{}_{seq}.cfg", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    let guard = CurlAuthConfigFile(path);
    let escaped = api_key
        .trim()
        .replace(['\r', '\n'], "")
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    writeln!(file, "header = \"Authorization: Bearer {escaped}\"")?;
    file.flush()?;
    Ok(guard)
}

fn split_http_status(raw: &str) -> (Option<u16>, &str) {
    if let Some((body, code_str)) = raw.rsplit_once('\n')
        && let Ok(code) = code_str.trim().parse::<u16>()
    {
        return (Some(code), body);
    }
    (None, raw)
}

fn fetch_models_http(api_key: &str) -> anyhow::Result<Vec<OpenRouterModel>> {
    let mut cmd = Command::new("curl");
    cmd.arg("-sS")
        .arg("-m")
        .arg("20")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-H")
        .arg("Accept: application/json");
    let _auth_cfg = if !api_key.trim().is_empty() {
        let cfg = write_curl_auth_config(api_key)?;
        cmd.arg("-K").arg(&cfg.0);
        Some(cfg)
    } else {
        None
    };
    cmd.arg("https://openrouter.ai/api/v1/models");
    let out = cmd.output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("curl failed: {}", err.trim());
    }
    let raw = String::from_utf8(out.stdout)?;
    let (status, body) = split_http_status(&raw);
    if let Some(code) = status
        && code >= 400
    {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body)
            && let Some(msg) = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
        {
            anyhow::bail!("OpenRouter HTTP {code}: {msg}");
        }
        anyhow::bail!("OpenRouter HTTP {code}");
    }
    parse_models_response(body)
}

fn send_chat_completion_http(
    api_key: &str,
    model: &str,
    messages: &[serde_json::Value],
    tools: &serde_json::Value,
) -> anyhow::Result<ChatCompletionResponse> {
    let payload = serde_json::json!({
        "model": model,
        "messages": messages,
        "tools": tools,
        "tool_choice": "auto",
    });
    let payload_bytes = serde_json::to_vec(&payload)?;
    let auth_cfg = write_curl_auth_config(api_key)?;

    let mut child = Command::new("curl")
        .arg("-sS")
        .arg("-m")
        .arg("90")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-X")
        .arg("POST")
        .arg("-K")
        .arg(&auth_cfg.0)
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-H")
        .arg("HTTP-Referer: https://github.com/flxzt/rnote")
        .arg("-H")
        .arg("X-Title: HyprNote")
        .arg("-d")
        .arg("@-")
        .arg("https://openrouter.ai/api/v1/chat/completions")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let write_res = if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&payload_bytes)
    } else {
        Ok(())
    };

    let out = child.wait_with_output()?;
    write_res?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("curl failed: {}", err.trim());
    }
    let raw = String::from_utf8(out.stdout)?;
    let (status, body) = split_http_status(&raw);
    if let Some(code) = status
        && code >= 400
    {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(body)
            && let Some(msg) = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
        {
            anyhow::bail!("OpenRouter HTTP {code}: {msg}");
        }
        anyhow::bail!("OpenRouter HTTP {code}");
    }
    parse_chat_completion_response(body)
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct RnAiChatPanel {
        pub(crate) appwindow: glib::WeakRef<RnAppWindow>,
        pub(crate) config: RefCell<AiChatConfig>,
        pub(crate) history: RefCell<Vec<serde_json::Value>>,
        pub(crate) busy: Cell<bool>,
        pub(crate) generation: Cell<u64>,
        pub(crate) model_ids: RefCell<Vec<String>>,
        pub(crate) syncing_model: Cell<bool>,

        pub(crate) settings_revealer: Revealer,
        pub(crate) api_key_entry: PasswordEntry,
        pub(crate) include_context_check: CheckButton,
        pub(crate) model_dropdown: DropDown,
        pub(crate) refresh_models_btn: Button,
        pub(crate) messages_box: GtkBox,
        pub(crate) messages_scroller: ScrolledWindow,
        pub(crate) input_view: TextView,
        pub(crate) send_btn: Button,
        pub(crate) status_label: Label,
    }

    impl Default for RnAiChatPanel {
        fn default() -> Self {
            Self {
                appwindow: glib::WeakRef::new(),
                config: RefCell::new(AiChatConfig::default()),
                history: RefCell::new(Vec::new()),
                busy: Cell::new(false),
                generation: Cell::new(0),
                model_ids: RefCell::new(DEFAULT_MODELS.iter().map(|s| s.to_string()).collect()),
                syncing_model: Cell::new(false),

                settings_revealer: Revealer::new(),
                api_key_entry: PasswordEntry::new(),
                include_context_check: CheckButton::with_label(&gettext("Include note context")),
                model_dropdown: DropDown::new(None::<StringList>, None::<gtk4::Expression>),
                refresh_models_btn: Button::from_icon_name("view-refresh-symbolic"),
                messages_box: GtkBox::new(Orientation::Vertical, 8),
                messages_scroller: ScrolledWindow::new(),
                input_view: TextView::new(),
                send_btn: Button::with_label(&gettext("Send")),
                status_label: Label::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RnAiChatPanel {
        const NAME: &'static str = "RnAiChatPanel";
        type Type = super::RnAiChatPanel;
        type ParentType = GtkBox;
    }

    impl ObjectImpl for RnAiChatPanel {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_orientation(Orientation::Vertical);
            obj.set_width_request(360);
            obj.set_vexpand(true);
            obj.add_css_class("background");
            obj.build_ui();
        }
    }

    impl WidgetImpl for RnAiChatPanel {}
    impl BoxImpl for RnAiChatPanel {}
}

glib::wrapper! {
    pub(crate) struct RnAiChatPanel(ObjectSubclass<imp::RnAiChatPanel>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl Default for RnAiChatPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl RnAiChatPanel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn build_ui(&self) {
        let imp = self.imp();

        // Top header bar
        let header = GtkBox::new(Orientation::Horizontal, 6);
        header.set_margin_top(8);
        header.set_margin_bottom(6);
        header.set_margin_start(10);
        header.set_margin_end(10);

        let title = Label::new(Some(&gettext("AI Assistant")));
        title.set_xalign(0.0);
        title.set_hexpand(true);
        title.add_css_class("heading");

        let clear_btn = Button::from_icon_name("edit-clear-all-symbolic");
        clear_btn.set_tooltip_text(Some(&gettext("Clear chat")));
        clear_btn.add_css_class("flat");

        let settings_btn = ToggleButton::new();
        settings_btn.set_icon_name("emblem-system-symbolic");
        settings_btn.set_tooltip_text(Some(&gettext("OpenRouter Settings")));
        settings_btn.add_css_class("flat");

        header.append(&title);
        header.append(&clear_btn);
        header.append(&settings_btn);
        self.append(&header);

        // Collapsible settings section (API key + include context)
        let settings_box = GtkBox::new(Orientation::Vertical, 6);
        settings_box.set_margin_start(10);
        settings_box.set_margin_end(10);
        settings_box.set_margin_bottom(8);

        let key_label = Label::new(Some(&gettext("OpenRouter API Key")));
        key_label.set_xalign(0.0);
        key_label.add_css_class("caption");
        imp.api_key_entry.set_show_peek_icon(true);
        imp.api_key_entry.set_hexpand(true);
        imp.include_context_check.set_active(true);

        let save_key_btn = Button::with_label(&gettext("Save Key"));
        save_key_btn.set_halign(Align::End);

        settings_box.append(&key_label);
        settings_box.append(&imp.api_key_entry);
        settings_box.append(&imp.include_context_check);
        settings_box.append(&save_key_btn);

        imp.settings_revealer
            .set_transition_type(RevealerTransitionType::SlideDown);
        imp.settings_revealer.set_reveal_child(false);
        imp.settings_revealer.set_child(Some(&settings_box));
        self.append(&imp.settings_revealer);

        settings_btn
            .bind_property("active", &imp.settings_revealer, "reveal-child")
            .bidirectional()
            .sync_create()
            .build();

        // Model selector row
        let model_row = GtkBox::new(Orientation::Horizontal, 6);
        model_row.set_margin_start(10);
        model_row.set_margin_end(10);
        model_row.set_margin_bottom(6);

        imp.model_dropdown.set_hexpand(true);
        imp.model_dropdown.set_enable_search(true);
        imp.refresh_models_btn
            .set_tooltip_text(Some(&gettext("Fetch models from OpenRouter")));
        imp.refresh_models_btn.add_css_class("flat");

        model_row.append(&imp.model_dropdown);
        model_row.append(&imp.refresh_models_btn);
        self.append(&model_row);

        self.append(&Separator::new(Orientation::Horizontal));

        // Transcript scroller
        imp.messages_box.set_margin_top(10);
        imp.messages_box.set_margin_bottom(10);
        imp.messages_box.set_margin_start(10);
        imp.messages_box.set_margin_end(10);

        imp.messages_scroller.set_vexpand(true);
        imp.messages_scroller
            .set_policy(PolicyType::Never, PolicyType::Automatic);
        imp.messages_scroller.set_child(Some(&imp.messages_box));
        self.append(&imp.messages_scroller);

        self.append(&Separator::new(Orientation::Horizontal));

        // Status label
        imp.status_label.set_xalign(0.0);
        imp.status_label.set_margin_start(10);
        imp.status_label.set_margin_end(10);
        imp.status_label.set_margin_top(4);
        imp.status_label.add_css_class("caption");
        imp.status_label.add_css_class("dim-label");
        imp.status_label.set_visible(false);
        self.append(&imp.status_label);

        // Composer row
        let composer = GtkBox::new(Orientation::Horizontal, 6);
        composer.set_margin_top(6);
        composer.set_margin_bottom(8);
        composer.set_margin_start(10);
        composer.set_margin_end(10);

        imp.input_view.set_wrap_mode(WrapMode::WordChar);
        imp.input_view.set_accepts_tab(false);
        imp.input_view.set_top_margin(6);
        imp.input_view.set_bottom_margin(6);
        imp.input_view.set_left_margin(8);
        imp.input_view.set_right_margin(8);

        let input_scroll = ScrolledWindow::new();
        input_scroll.set_hexpand(true);
        input_scroll.set_min_content_height(52);
        input_scroll.set_max_content_height(120);
        input_scroll.set_policy(PolicyType::Never, PolicyType::Automatic);
        input_scroll.add_css_class("frame");
        input_scroll.set_child(Some(&imp.input_view));

        imp.send_btn.add_css_class("suggested-action");
        imp.send_btn.set_valign(Align::End);

        composer.append(&input_scroll);
        composer.append(&imp.send_btn);
        self.append(&composer);

        // Load config and populate models
        let cfg = load_config_from(&default_config_path());
        imp.api_key_entry.set_text(&cfg.api_key);
        imp.include_context_check.set_active(cfg.include_context);
        if cfg.api_key.trim().is_empty() {
            settings_btn.set_active(true);
        }
        let initial_model = cfg.model.clone();
        *imp.config.borrow_mut() = cfg;
        self.set_models_list(
            DEFAULT_MODELS.iter().map(|s| s.to_string()).collect(),
            &initial_model,
        );

        // Signal wiring
        save_key_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            #[weak]
            settings_btn,
            move |_| {
                panel.save_current_config();
                settings_btn.set_active(false);
                panel.set_status(&gettext("Saved OpenRouter settings."));
            }
        ));

        imp.include_context_check.connect_toggled(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.save_current_config();
            }
        ));

        imp.model_dropdown.connect_selected_notify(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                if panel.imp().syncing_model.get() {
                    return;
                }
                panel.save_current_config();
            }
        ));

        imp.refresh_models_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.refresh_models();
            }
        ));

        clear_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.clear_chat();
            }
        ));

        imp.send_btn.connect_clicked(clone!(
            #[weak(rename_to = panel)]
            self,
            move |_| {
                panel.send_prompt();
            }
        ));

        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(clone!(
            #[weak(rename_to = panel)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, mods| {
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                    && !mods.contains(gdk::ModifierType::SHIFT_MASK)
                {
                    panel.send_prompt();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        imp.input_view.add_controller(key_ctrl);
    }

    pub(crate) fn init(&self, appwindow: &RnAppWindow) {
        self.imp().appwindow.set(Some(appwindow));
    }

    fn save_current_config(&self) {
        let imp = self.imp();
        let selected_idx = imp.model_dropdown.selected() as usize;
        let selected_model = imp
            .model_ids
            .borrow()
            .get(selected_idx)
            .cloned()
            .unwrap_or_else(default_model);

        let cfg = AiChatConfig {
            api_key: imp.api_key_entry.text().to_string(),
            model: selected_model,
            include_context: imp.include_context_check.is_active(),
        };
        *imp.config.borrow_mut() = cfg.clone();
        if let Err(e) = save_config_to(&default_config_path(), &cfg) {
            error!("Failed to save AI chat config: {e:?}");
        }
    }

    fn set_models_list(&self, mut ids: Vec<String>, selected: &str) {
        let imp = self.imp();
        if !selected.trim().is_empty() && !ids.iter().any(|m| m == selected) {
            ids.insert(0, selected.to_string());
        }
        if ids.is_empty() {
            ids = DEFAULT_MODELS.iter().map(|s| s.to_string()).collect();
        }
        imp.syncing_model.set(true);
        let str_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let model_list = StringList::new(&str_refs);
        imp.model_dropdown.set_model(Some(&model_list));
        if let Some(pos) = ids.iter().position(|m| m == selected) {
            imp.model_dropdown.set_selected(pos as u32);
        }
        *imp.model_ids.borrow_mut() = ids;
        imp.syncing_model.set(false);
    }

    fn set_status(&self, text: &str) {
        let lbl = &self.imp().status_label;
        if text.is_empty() {
            lbl.set_visible(false);
            lbl.set_text("");
        } else {
            lbl.set_text(text);
            lbl.set_visible(true);
        }
    }

    fn append_bubble(&self, role: &str, text: &str, is_tool: bool) {
        let imp = self.imp();
        let card = GtkBox::new(Orientation::Vertical, 2);
        card.set_margin_bottom(4);

        let role_lbl = Label::new(Some(role));
        role_lbl.set_xalign(0.0);
        role_lbl.add_css_class(if is_tool { "caption" } else { "heading" });
        if is_tool {
            role_lbl.add_css_class("dim-label");
        }
        card.append(&role_lbl);

        if !text.is_empty() {
            let body = Label::new(Some(text));
            body.set_xalign(0.0);
            body.set_wrap(true);
            body.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            body.set_selectable(true);
            if is_tool {
                body.add_css_class("caption");
                body.add_css_class("dim-label");
            }
            card.append(&body);
        }

        imp.messages_box.append(&card);

        let scroller = imp.messages_scroller.clone();
        glib::idle_add_local_once(move || {
            let adj = scroller.vadjustment();
            adj.set_value(adj.upper());
        });
    }

    fn clear_chat(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        imp.busy.set(false);
        imp.send_btn.set_sensitive(true);
        imp.history.borrow_mut().clear();
        while let Some(child) = imp.messages_box.first_child() {
            imp.messages_box.remove(&child);
        }
        self.set_status("");
    }

    fn refresh_models(&self) {
        self.save_current_config();
        let api_key = self.imp().config.borrow().api_key.clone();
        let current_model = self.imp().config.borrow().model.clone();
        self.imp().refresh_models_btn.set_sensitive(false);
        self.set_status(&gettext("Fetching OpenRouter models..."));

        let panel_weak = self.downgrade();
        glib::spawn_future_local(async move {
            let res = blocking::unblock(move || fetch_models_http(&api_key)).await;
            let Some(panel) = panel_weak.upgrade() else {
                return;
            };
            panel.imp().refresh_models_btn.set_sensitive(true);
            match res {
                Ok(models) => {
                    let count = models.len();
                    let ids: Vec<String> = models.into_iter().map(|m| m.id).collect();
                    panel.set_models_list(ids, &current_model);
                    panel.set_status(&format!("Loaded {count} OpenRouter models."));
                }
                Err(e) => {
                    panel.set_status(&format!("Failed to load models: {e}"));
                }
            }
        });
    }

    fn send_prompt(&self) {
        let imp = self.imp();
        if imp.busy.get() {
            return;
        }
        self.save_current_config();
        let cfg = imp.config.borrow().clone();
        if cfg.api_key.trim().is_empty() {
            imp.settings_revealer.set_reveal_child(true);
            self.set_status(&gettext("Please enter your OpenRouter API key first."));
            return;
        }

        let buf = imp.input_view.buffer();
        let prompt = buf
            .text(&buf.start_iter(), &buf.end_iter(), false)
            .to_string();
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }

        let Some(appwindow) = imp.appwindow.upgrade() else {
            return;
        };
        buf.set_text("");

        imp.busy.set(true);
        imp.send_btn.set_sensitive(false);
        self.set_status(&gettext("Thinking..."));
        self.append_bubble(&gettext("You"), &prompt, false);

        imp.history
            .borrow_mut()
            .push(serde_json::json!({"role": "user", "content": prompt}));

        let context_json = if cfg.include_context {
            appwindow.active_tab_canvas().and_then(|canvas| {
                let engine_ref = canvas.try_engine_ref().ok()?;
                let mut val = serde_json::json!({
                    "inspect": rnote_engine::mcp::inspect_engine(&engine_ref),
                    "pages": rnote_engine::page_html::list_pages_summary(&engine_ref),
                });
                if let Some(path) = canvas.output_file().and_then(|f| f.path())
                    && let Some(obj) = val.as_object_mut()
                {
                    obj.insert(
                        "active_file_path".to_string(),
                        serde_json::json!(path.display().to_string()),
                    );
                }
                Some(serde_json::to_string(&val).unwrap_or_default())
            })
        } else {
            None
        };

        let generation = imp.generation.get();
        let panel_weak = self.downgrade();
        glib::spawn_future_local(async move {
            const BASE_SYS_PROMPT: &str = "You are HyprNote's built-in agentic AI assistant. Each notebook page is represented as inspectable, editable HTML containing embedded handwriting SVGs, Markdown/LaTeX text blocks, shapes, images, and HTML/CSS/JS artifacts.\n\nUse coding-agent tools to inspect and edit notebooks:\n- `rnote_list_pages` / `rnote_read_page` / `rnote_grep_pages`: inspect pages line-by-line (including handwriting SVGs, text, shapes, images, and artifact code).\n- `rnote_render_page`: render a single page (`page_index`, default `bitmap_scalefactor: 0.5`) as a PNG image so you can visually read handwriting, diagrams, and layout quickly.\n- `rnote_edit_page` / `rnote_write_page`: edit or rewrite a page's HTML and sync changes live to the open document (or directly into a closed `.rnote` file if `file_path` is provided).\n- `rnote_add_html_graphic` / `rnote_list_html_graphics` / `rnote_get_html_graphic` / `rnote_update_html_graphic`: create and edit rich (including animated CSS/JS) HTML artifacts.\n- `rnote_add_text` / `rnote_update_text` / `rnote_add_shape` / `rnote_edit_shape` / `rnote_move_strokes` / `rnote_delete_strokes` / `rnote_set_background`.\n\nAlways inspect the relevant page(s) with `rnote_list_pages` and `rnote_read_page` (and `rnote_render_page` when you need to visually see handwriting/drawings) before making edits so you avoid overlapping existing content.";
            let tools = rnote_engine::mcp::openai_tools_schema();
            let first_round_sys_prompt = context_json.as_ref().map(|ctx| {
                format!("{BASE_SYS_PROMPT}\n\nCurrent active note state (JSON):\n{ctx}")
            });
            for round in 0..MAX_TOOL_ROUNDS {
                let Some(panel) = panel_weak.upgrade() else {
                    return;
                };
                if panel.imp().generation.get() != generation {
                    return;
                }
                let mut msgs = Vec::new();
                let sys_prompt = if round == 0 {
                    first_round_sys_prompt
                        .as_deref()
                        .unwrap_or(BASE_SYS_PROMPT)
                } else {
                    BASE_SYS_PROMPT
                };
                msgs.push(serde_json::json!({"role": "system", "content": sys_prompt}));
                msgs.extend(panel.imp().history.borrow().iter().cloned());

                let api_key = cfg.api_key.clone();
                let model = cfg.model.clone();
                let tools_clone = tools.clone();

                let resp = blocking::unblock(move || {
                    send_chat_completion_http(&api_key, &model, &msgs, &tools_clone)
                })
                .await;

                let Some(panel) = panel_weak.upgrade() else {
                    return;
                };
                if panel.imp().generation.get() != generation {
                    return;
                }

                match resp {
                    Ok(reply) => {
                        if reply.tool_calls.is_empty() {
                            if let Some(text) = &reply.content {
                                panel.imp().history.borrow_mut().push(
                                    serde_json::json!({"role": "assistant", "content": text}),
                                );
                                panel.append_bubble(&gettext("Assistant"), text, false);
                            } else {
                                panel.append_bubble(
                                    &gettext("Assistant"),
                                    &gettext("(Empty response)"),
                                    false,
                                );
                            }
                            panel.set_status("");
                            panel.imp().busy.set(false);
                            panel.imp().send_btn.set_sensitive(true);
                            return;
                        }

                        panel
                            .imp()
                            .history
                            .borrow_mut()
                            .push(reply.raw_message.clone());

                        if let Some(text) = &reply.content {
                            panel.append_bubble(&gettext("Assistant"), text, false);
                        }

                        let Some(appwindow) = panel.imp().appwindow.upgrade() else {
                            break;
                        };
                        let Some(canvas_weak) =
                            appwindow.active_tab_canvas().map(|c| c.downgrade())
                        else {
                            panel.append_bubble(
                                &gettext("Tool"),
                                &gettext("No active note canvas available."),
                                true,
                            );
                            break;
                        };

                        let mut rendered_page_images: Vec<(usize, f64, String)> = Vec::new();
                        for tc in reply.tool_calls {
                            let raw_args = tc.function.arguments.trim();
                            let parsed_args: Result<serde_json::Value, _> = if raw_args.is_empty() {
                                Ok(serde_json::json!({}))
                            } else {
                                serde_json::from_str(raw_args)
                            };

                            let exec_res = match parsed_args {
                                Err(parse_err) => Err(anyhow::anyhow!(
                                    "Invalid JSON arguments for '{}': {parse_err}",
                                    tc.function.name
                                )),
                                Ok(args) if tc.function.name == "rnote_add_html_graphic" => {
                                    let html = args
                                        .get("html")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let css = args
                                        .get("css")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let js = args
                                        .get("js")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("")
                                        .to_string();
                                    let x = args.get("x").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
                                    let y = args.get("y").and_then(|v| v.as_f64()).unwrap_or(f64::NAN);
                                    let width = args
                                        .get("width")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(400.0);
                                    let height = args
                                        .get("height")
                                        .and_then(|v| v.as_f64())
                                        .unwrap_or(300.0);
                                    let animated = args.get("animated").and_then(|v| v.as_bool());
                                    let fps = args
                                        .get("fps")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(1, 30) as u8)
                                        .unwrap_or(15);
                                    let duration_ms = args
                                        .get("duration_ms")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(250, 15_000) as u32)
                                        .unwrap_or(3000);
                                    if html.is_empty()
                                        || !x.is_finite()
                                        || !y.is_finite()
                                        || !width.is_finite()
                                        || !height.is_finite()
                                    {
                                        Err(anyhow::anyhow!(
                                            "Missing or non-finite parameters for rnote_add_html_graphic"
                                        ))
                                    } else {
                                        let rendered = blocking::unblock(move || {
                                            rnote_engine::mcp::render_html_artifact_at(
                                                &html,
                                                &css,
                                                &js,
                                                x,
                                                y,
                                                width,
                                                height,
                                                animated,
                                                fps,
                                                duration_ms,
                                            )
                                        })
                                        .await;
                                        let Some(panel) = panel_weak.upgrade() else {
                                            return;
                                        };
                                        if panel.imp().generation.get() != generation {
                                            return;
                                        }
                                        match rendered {
                                            Ok(stroke) => match canvas_weak.upgrade() {
                                                Some(canvas) => match canvas.try_engine_mut() {
                                                    Ok(mut engine) => {
                                                        rnote_engine::mcp::insert_rendered_stroke(
                                                            &mut engine,
                                                            stroke,
                                                        )
                                                        .and_then(|(res, flags)| {
                                                            Ok((serde_json::to_value(res)?, flags))
                                                        })
                                                    }
                                                    Err(_) => Err(anyhow::anyhow!(
                                                        "Canvas engine is currently busy"
                                                    )),
                                                },
                                                None => Err(anyhow::anyhow!(
                                                    "Target canvas tab was closed"
                                                )),
                                            },
                                            Err(e) => Err(e),
                                        }
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_update_html_graphic" => {
                                    let stroke_id = args
                                        .get("stroke_id")
                                        .and_then(|v| v.as_u64());
                                    let html = args
                                        .get("html")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let css = args
                                        .get("css")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let js = args
                                        .get("js")
                                        .and_then(|v| v.as_str())
                                        .map(ToString::to_string);
                                    let width = args.get("width").and_then(|v| v.as_f64());
                                    let height = args.get("height").and_then(|v| v.as_f64());
                                    let animated = args.get("animated").and_then(|v| v.as_bool());
                                    let fps = args
                                        .get("fps")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(1, 30) as u8);
                                    let duration_ms = args
                                        .get("duration_ms")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n.clamp(250, 15_000) as u32);
                                    if let Some(stroke_id) = stroke_id {
                                        let spec = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::mcp::prepare_update_html_graphic(
                                                        &engine,
                                                        stroke_id,
                                                        html,
                                                        css,
                                                        js,
                                                        width,
                                                        height,
                                                        animated,
                                                        fps,
                                                        duration_ms,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match spec {
                                            Ok(spec) => {
                                                let rendered = blocking::unblock(move || {
                                                    rnote_engine::mcp::render_html_artifact_at(
                                                        &spec.html,
                                                        &spec.css,
                                                        &spec.js,
                                                        spec.x,
                                                        spec.y,
                                                        spec.width,
                                                        spec.height,
                                                        spec.animated,
                                                        spec.fps,
                                                        spec.duration_ms,
                                                    )
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok(stroke) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::mcp::replace_rendered_stroke(
                                                                    &mut engine,
                                                                    stroke_id,
                                                                    stroke,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'stroke_id' parameter for rnote_update_html_graphic"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_edit_page" => {
                                    let page_index = args
                                        .get("page_index")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n as usize);
                                    let target = args.get("target").and_then(|v| v.as_str());
                                    let replacement = args.get("replacement").and_then(|v| v.as_str());
                                    if let (Some(page_index), Some(target), Some(replacement)) =
                                        (page_index, target, replacement)
                                    {
                                        let plan_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::mcp::apply_edit_page_target(
                                                        &engine,
                                                        page_index,
                                                        target,
                                                        replacement,
                                                    )
                                                    .and_then(|new_html| {
                                                        rnote_engine::page_html::prepare_page_html_sync(
                                                            &engine,
                                                            page_index,
                                                            &new_html,
                                                        )
                                                    })
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match plan_res {
                                            Ok(plan) => {
                                                let rendered = blocking::unblock(move || {
                                                    let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                                    Ok::<_, anyhow::Error>((plan, arts))
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok((plan, arts)) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::page_html::commit_page_html_sync(
                                                                    &mut engine,
                                                                    plan,
                                                                    arts,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index', 'target', or 'replacement' for rnote_edit_page"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_write_page" => {
                                    let page_index = args
                                        .get("page_index")
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n as usize);
                                    let html = args.get("html").and_then(|v| v.as_str());
                                    if let (Some(page_index), Some(html)) = (page_index, html) {
                                        let plan_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    rnote_engine::page_html::prepare_page_html_sync(
                                                        &engine,
                                                        page_index,
                                                        html,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match plan_res {
                                            Ok(plan) => {
                                                let rendered = blocking::unblock(move || {
                                                    let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                                    Ok::<_, anyhow::Error>((plan, arts))
                                                })
                                                .await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match rendered {
                                                    Ok((plan, arts)) => match canvas_weak.upgrade() {
                                                        Some(canvas) => match canvas.try_engine_mut() {
                                                            Ok(mut engine) => {
                                                                rnote_engine::page_html::commit_page_html_sync(
                                                                    &mut engine,
                                                                    plan,
                                                                    arts,
                                                                )
                                                                .and_then(|(res, flags)| {
                                                                    Ok((
                                                                        serde_json::to_value(res)?,
                                                                        flags,
                                                                    ))
                                                                })
                                                            }
                                                            Err(_) => Err(anyhow::anyhow!(
                                                                "Canvas engine is currently busy"
                                                            )),
                                                        },
                                                        None => Err(anyhow::anyhow!(
                                                            "Target canvas tab was closed"
                                                        )),
                                                    },
                                                    Err(e) => Err(e),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index' or 'html' for rnote_write_page"
                                        ))
                                    }
                                }
                                Ok(args) if tc.function.name == "rnote_render_page" => {
                                    if let Some(page_index) =
                                        args.get("page_index").and_then(|v| v.as_u64())
                                    {
                                        let page_idx = page_index as usize;
                                        let scale = args
                                            .get("bitmap_scalefactor")
                                            .or_else(|| args.get("scale"))
                                            .and_then(|v| v.as_f64())
                                            .unwrap_or(0.5)
                                            .clamp(0.1, 3.0);
                                        let rx_res = match canvas_weak.upgrade() {
                                            Some(canvas) => match canvas.try_engine_ref() {
                                                Ok(engine) => {
                                                    Ok(engine.export_doc_page_png(page_idx, scale))
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            },
                                            None => Err(anyhow::anyhow!(
                                                "Target canvas tab was closed"
                                            )),
                                        };
                                        match rx_res {
                                            Ok(rx) => {
                                                let png_res = rx.await;
                                                let Some(panel) = panel_weak.upgrade() else {
                                                    return;
                                                };
                                                if panel.imp().generation.get() != generation {
                                                    return;
                                                }
                                                match png_res {
                                                    Ok(Ok(bytes)) => {
                                                        use base64::Engine as _;
                                                        let b64 = base64::engine::general_purpose::STANDARD
                                                            .encode(bytes);
                                                        rendered_page_images.push((
                                                            page_idx,
                                                            scale,
                                                            b64,
                                                        ));
                                                        Ok((
                                                            serde_json::json!({
                                                                "page_index": page_idx,
                                                                "bitmap_scalefactor": scale,
                                                                "status": "rendered_image_attached"
                                                            }),
                                                            rnote_engine::WidgetFlags::default(),
                                                        ))
                                                    }
                                                    Ok(Err(e)) => Err(e),
                                                    Err(e) => Err(anyhow::anyhow!(
                                                        "Page PNG render channel closed: {e}"
                                                    )),
                                                }
                                            }
                                            Err(e) => Err(e),
                                        }
                                    } else {
                                        Err(anyhow::anyhow!(
                                            "Missing 'page_index' for rnote_render_page"
                                        ))
                                    }
                                }
                                Ok(args) => match canvas_weak.upgrade() {
                                    Some(canvas) => {
                                        let read_only = match canvas.try_engine_ref() {
                                            Ok(engine) => {
                                                rnote_engine::mcp::execute_engine_tool_ref(
                                                    &engine,
                                                    &tc.function.name,
                                                    &args,
                                                )
                                            }
                                            Err(_) => Some(Err(anyhow::anyhow!(
                                                "Canvas engine is currently busy"
                                            ))),
                                        };
                                        if let Some(res) = read_only {
                                            res
                                        } else {
                                            match canvas.try_engine_mut() {
                                                Ok(mut engine) => {
                                                    rnote_engine::mcp::execute_engine_tool(
                                                        &mut engine,
                                                        &tc.function.name,
                                                        &args,
                                                    )
                                                }
                                                Err(_) => Err(anyhow::anyhow!(
                                                    "Canvas engine is currently busy"
                                                )),
                                            }
                                        }
                                    }
                                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                                },
                            };

                            let tool_content = match exec_res {
                                Ok((val, flags)) => {
                                    let should_redraw = flags.redraw || flags.store_modified;
                                    if let Some(canvas) = canvas_weak.upgrade() {
                                        canvas.emit_handle_widget_flags(flags);
                                        if should_redraw {
                                            canvas.queue_draw();
                                        }
                                    }
                                    panel.append_bubble(
                                        &format!("✓ {}", tc.function.name),
                                        "",
                                        true,
                                    );
                                    debug!("AI tool '{}' succeeded", tc.function.name);
                                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string())
                                }
                                Err(err) => {
                                    panel.append_bubble(
                                        &format!("✗ {}", tc.function.name),
                                        &err.to_string(),
                                        true,
                                    );
                                    serde_json::json!({"error": err.to_string()}).to_string()
                                }
                            };

                            panel.imp().history.borrow_mut().push(serde_json::json!({
                                "role": "tool",
                                "tool_call_id": tc.id,
                                "content": tool_content,
                            }));
                        }

                        if !rendered_page_images.is_empty() {
                            // Strip base64 PNG blobs from earlier turns/rounds so history does not
                            // grow unboundedly and re-upload old page screenshots on every request.
                            {
                                let mut hist = panel.imp().history.borrow_mut();
                                for msg in hist.iter_mut() {
                                    if msg.get("role").and_then(|r| r.as_str()) == Some("user")
                                        && let Some(arr) =
                                            msg.get("content").and_then(|c| c.as_array())
                                        && arr.iter().any(|p| {
                                            p.get("type").and_then(|t| t.as_str())
                                                == Some("image_url")
                                        })
                                    {
                                        let summary = arr
                                            .iter()
                                            .find_map(|p| p.get("text").and_then(|t| t.as_str()))
                                            .unwrap_or("Rendered Rnote page image(s)");
                                        msg["content"] = serde_json::json!(format!(
                                            "[{summary} — omitted from older turn to save bandwidth]"
                                        ));
                                    }
                                }
                            }
                            let mut parts: Vec<serde_json::Value> = Vec::new();
                            let desc = rendered_page_images
                                .iter()
                                .map(|(idx, scale, _)| {
                                    format!("page_index {idx} (scale {scale})")
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            parts.push(serde_json::json!({
                                "type": "text",
                                "text": format!("Rendered Rnote page image(s): {desc}")
                            }));
                            for (_, _, b64) in rendered_page_images {
                                parts.push(serde_json::json!({
                                    "type": "image_url",
                                    "image_url": {
                                        "url": format!("data:image/png;base64,{b64}")
                                    }
                                }));
                            }
                            panel.imp().history.borrow_mut().push(serde_json::json!({
                                "role": "user",
                                "content": parts,
                            }));
                        }

                        panel.set_status(&gettext("Applying changes & continuing..."));
                    }
                    Err(e) => {
                        panel.append_bubble(&gettext("Error"), &e.to_string(), false);
                        panel.set_status(&gettext("Request failed."));
                        panel.imp().busy.set(false);
                        panel.imp().send_btn.set_sensitive(true);
                        return;
                    }
                }
            }

            if let Some(panel) = panel_weak.upgrade() {
                panel.set_status("");
                panel.imp().busy.set(false);
                panel.imp().send_btn.set_sensitive(true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_chat_config_roundtrip_tempdir() {
        let dir = std::env::temp_dir().join(format!("rnote_ai_chat_test_{}", uuid::Uuid::new_v4()));
        let path = dir.join("rnote").join("ai_chat.json");
        let cfg = AiChatConfig {
            api_key: "sk-or-v1-test-key".to_string(),
            model: "anthropic/claude-sonnet-4".to_string(),
            include_context: false,
        };
        save_config_to(&path, &cfg).expect("save config");
        let loaded = load_config_from(&path);
        assert_eq!(loaded, cfg);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_openrouter_models_and_tool_call_responses() {
        let models_json = r#"{"data":[{"id":"openai/gpt-4o-mini","name":"GPT-4o Mini"},{"id":"anthropic/claude-sonnet-4","name":"Claude Sonnet 4"}]}"#;
        let models = parse_models_response(models_json).expect("models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "anthropic/claude-sonnet-4");
        assert_eq!(models[1].id, "openai/gpt-4o-mini");

        let chat_json = r#"{
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_123",
                        "type": "function",
                        "function": {
                            "name": "rnote_add_text",
                            "arguments": "{\"text\":\"Hello\",\"x\":100,\"y\":120}"
                        }
                    }]
                }
            }]
        }"#;
        let parsed = parse_chat_completion_response(chat_json).expect("chat response");
        assert!(parsed.content.is_none());
        assert_eq!(parsed.tool_calls.len(), 1);
        assert_eq!(parsed.tool_calls[0].id, "call_123");
        assert_eq!(parsed.tool_calls[0].function.name, "rnote_add_text");
    }
}
