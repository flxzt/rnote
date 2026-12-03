//! Local IPC server exposing open Rnote tabs to `rnote-cli mcp`.
//!
//! Listens on a Unix domain socket (`rnote_engine::mcp::default_ipc_socket_path()`)
//! in a background thread and dispatches every request safely onto the GTK main
//! thread via `glib::MainContext::default().invoke(...)`.

use crate::{RnApp, RnAppWindow, RnCanvas};
use base64::Engine as _;
use futures::{FutureExt as _, StreamExt};
use gtk4::{gio, glib, prelude::*};
use rnote_engine::engine::export::{DocPagesExportFormat, DocPagesExportPrefs};
use rnote_engine::mcp::{
    McpIpcRequest, McpIpcResponse, McpOpenTabInfo, apply_mutation, default_ipc_socket_path,
    inspect_engine,
};
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc;
use tracing::{debug, error, warn};

/// A unit of work sent from an IPC client thread to the GTK main thread.
///
/// The request is dispatched on the main thread (which owns the GTK objects) and
/// the response is returned over the embedded channel.
struct IpcJob {
    req: McpIpcRequest,
    resp: mpsc::SyncSender<McpIpcResponse>,
}

#[cfg(unix)]
pub(crate) fn start_ipc_server(app_weak: glib::WeakRef<RnApp>) {
    use std::os::unix::net::{UnixListener, UnixStream};

    // Requests arrive on the IPC threads but must be handled on the GTK main
    // thread, which owns the (non-`Send`) application and canvas objects. A
    // local future drains the job queue on the main context; `spawn_local`
    // does not require the future to be `Send`.
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<IpcJob>();
    glib::MainContext::default().spawn_local(async move {
        while let Some(job) = rx.next().await {
            let app_weak = app_weak.clone();
            glib::MainContext::default().spawn_local(async move {
                let resp = match std::panic::AssertUnwindSafe(handle_request_on_main(
                    job.req, &app_weak,
                ))
                .catch_unwind()
                .await
                {
                    Ok(resp) => resp,
                    Err(panic_payload) => {
                        let msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                            (*s).to_string()
                        } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                            s.clone()
                        } else {
                            "unknown panic".to_string()
                        };
                        error!("MCP main-thread handler panicked: {msg}");
                        McpIpcResponse::err(format!("Internal Rnote IPC panic: {msg}"))
                    }
                };
                let _ = job.resp.send(resp);
            });
        }
    });

    std::thread::Builder::new()
        .name("rnote-mcp-ipc".to_string())
        .spawn(move || {
            let sock_path = default_ipc_socket_path();
            if sock_path.exists() {
                // Only remove stale socket if no live instance is listening on it.
                if UnixStream::connect(&sock_path).is_ok() {
                    debug!(
                        "Another Rnote instance is already listening on '{}'",
                        sock_path.display()
                    );
                    return;
                }
                let _ = std::fs::remove_file(&sock_path);
            }

            let listener = match UnixListener::bind(&sock_path) {
                Ok(l) => l,
                Err(e) => {
                    warn!(
                        "Failed to bind MCP IPC socket '{}': {e:?}",
                        sock_path.display()
                    );
                    return;
                }
            };
            debug!("MCP IPC server listening on '{}'", sock_path.display());

            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                let tx = tx.clone();
                std::thread::spawn(move || handle_client(stream, tx));
            }
        })
        .ok();
}

#[cfg(not(unix))]
pub(crate) fn start_ipc_server(_app_weak: glib::WeakRef<RnApp>) {}

#[cfg(unix)]
fn handle_client(
    stream: std::os::unix::net::UnixStream,
    tx: futures::channel::mpsc::UnboundedSender<IpcJob>,
) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut writer = stream;
    let mut line = String::new();

    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let response = match serde_json::from_str::<McpIpcRequest>(trimmed) {
                Ok(req) => dispatch_to_main_thread(&tx, req),
                Err(e) => McpIpcResponse::err(format!("Invalid IPC request: {e}")),
            };
            if let Ok(json) = serde_json::to_string(&response) {
                if writeln!(writer, "{json}").is_err() || writer.flush().is_err() {
                    break;
                }
            }
        }
        line.clear();
    }
}

fn dispatch_to_main_thread(
    tx: &futures::channel::mpsc::UnboundedSender<IpcJob>,
    req: McpIpcRequest,
) -> McpIpcResponse {
    let (resp_tx, resp_rx) = mpsc::sync_channel(1);

    if tx.unbounded_send(IpcJob { req, resp: resp_tx }).is_err() {
        return McpIpcResponse::err("GTK main thread dispatch channel is closed".to_string());
    }

    resp_rx
        .recv()
        .unwrap_or_else(|e| McpIpcResponse::err(format!("GTK main thread dispatch failed: {e}")))
}

fn collect_tabs(app: &RnApp) -> Vec<(usize, usize, bool, RnCanvas)> {
    let mut tabs = Vec::new();
    let active_window = app.active_window();

    for (win_idx, window) in app.windows().into_iter().enumerate() {
        let Ok(appwindow) = window.downcast::<RnAppWindow>() else {
            continue;
        };
        let is_active_win = active_window
            .as_ref()
            .is_some_and(|w| w == appwindow.upcast_ref::<gtk4::Window>());
        let active_canvas = appwindow.active_tab_canvas();

        for (tab_idx, wrapper) in appwindow.get_all_tabs().into_iter().enumerate() {
            let canvas = wrapper.canvas();
            let is_active = is_active_win && active_canvas.as_ref().is_some_and(|ac| ac == &canvas);
            tabs.push((win_idx, tab_idx, is_active, canvas));
        }
    }

    tabs
}

fn resolve_tab(app: &RnApp, tab_index: Option<usize>) -> Result<RnCanvas, String> {
    let tabs = collect_tabs(app);
    if tabs.is_empty() {
        return Err("No open Rnote tabs found".to_string());
    }

    if let Some(idx) = tab_index {
        tabs.into_iter()
            .nth(idx)
            .map(|(_, _, _, canvas)| canvas)
            .ok_or_else(|| format!("Tab index {idx} out of range"))
    } else {
        tabs.iter()
            .find(|(_, _, is_active, _)| *is_active)
            .or_else(|| tabs.first())
            .map(|(_, _, _, canvas)| canvas.clone())
            .ok_or_else(|| "No active tab found".to_string())
    }
}

async fn handle_request_on_main(
    req: McpIpcRequest,
    app_weak: &glib::WeakRef<RnApp>,
) -> McpIpcResponse {
    let Some(app) = app_weak.upgrade() else {
        return McpIpcResponse::err("Rnote application is shutting down");
    };

    match req {
        McpIpcRequest::ListOpenTabs => {
            let infos: Vec<McpOpenTabInfo> = collect_tabs(&app)
                .into_iter()
                .enumerate()
                .map(|(global_idx, (win_idx, _local_idx, is_active, canvas))| {
                    let file_path = canvas
                        .output_file()
                        .and_then(|f: gio::File| f.path())
                        .map(|p| p.display().to_string());
                    let stroke_count = canvas
                        .try_engine_ref()
                        .map(|e| e.store.n_strokes())
                        .unwrap_or(0);
                    McpOpenTabInfo {
                        window_index: win_idx,
                        tab_index: global_idx,
                        is_active,
                        title: canvas.doc_title_display(),
                        file_path,
                        unsaved_changes: canvas.unsaved_changes(),
                        stroke_count,
                    }
                })
                .collect();
            McpIpcResponse::ok(infos)
        }
        McpIpcRequest::InspectTab { tab_index } => {
            let canvas = match resolve_tab(&app, tab_index) {
                Ok(c) => c,
                Err(e) => return McpIpcResponse::err(e),
            };
            let Ok(engine) = canvas.try_engine_ref() else {
                return McpIpcResponse::err("Canvas engine is currently busy");
            };
            let ctx = inspect_engine(&engine);
            McpIpcResponse::ok(ctx)
        }
        McpIpcRequest::RenderTabPng {
            tab_index,
            bitmap_scalefactor,
        } => {
            let canvas = match resolve_tab(&app, tab_index) {
                Ok(c) => c,
                Err(e) => return McpIpcResponse::err(e),
            };
            let mut prefs = DocPagesExportPrefs::default();
            prefs.export_format = DocPagesExportFormat::Png;
            if let Some(scale) = bitmap_scalefactor {
                prefs.bitmap_scalefactor = scale.clamp(0.25, 3.0);
            }
            let rx = {
                let Ok(engine) = canvas.try_engine_ref() else {
                    return McpIpcResponse::err("Canvas engine is currently busy");
                };
                engine.export_doc_pages(Some(prefs))
            };
            match rx.await {
                Ok(Ok(pages)) => {
                    let encoded: Vec<String> = pages
                        .into_iter()
                        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
                        .collect();
                    McpIpcResponse::ok(serde_json::json!({ "pages_base64_png": encoded }))
                }
                Ok(Err(e)) => {
                    error!("MCP PNG render failed: {e:?}");
                    McpIpcResponse::err(format!("PNG render failed: {e}"))
                }
                Err(e) => McpIpcResponse::err(format!("PNG render channel closed: {e}")),
            }
        }
        McpIpcRequest::RenderTabPagePng {
            tab_index,
            page_index,
            bitmap_scalefactor,
        } => {
            let canvas = match resolve_tab(&app, tab_index) {
                Ok(c) => c,
                Err(e) => return McpIpcResponse::err(e),
            };
            let scale = bitmap_scalefactor.unwrap_or(0.5).clamp(0.1, 3.0);
            let rx = {
                let Ok(engine) = canvas.try_engine_ref() else {
                    return McpIpcResponse::err("Canvas engine is currently busy");
                };
                engine.export_doc_page_png(page_index, scale)
            };
            match rx.await {
                Ok(Ok(bytes)) => {
                    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                    McpIpcResponse::ok(serde_json::json!({
                        "page_index": page_index,
                        "png_base64": encoded,
                    }))
                }
                Ok(Err(e)) => {
                    error!("MCP single-page PNG render failed: {e:?}");
                    McpIpcResponse::err(format!("Page PNG render failed: {e}"))
                }
                Err(e) => McpIpcResponse::err(format!("Page PNG render channel closed: {e}")),
            }
        }
        McpIpcRequest::MutateTab {
            tab_index,
            mutation,
        } => {
            let canvas_weak = match resolve_tab(&app, tab_index) {
                Ok(c) => c.downgrade(),
                Err(e) => return McpIpcResponse::err(e),
            };
            let outcome = match mutation {
                rnote_engine::mcp::McpMutation::AddHtmlGraphic {
                    html,
                    css,
                    js,
                    x,
                    y,
                    width,
                    height,
                    animated,
                    fps,
                    duration_ms,
                } => {
                    let w = width.unwrap_or(400.0);
                    let h = height.unwrap_or(300.0);
                    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
                        Err(anyhow::anyhow!(
                            "HTML graphic coordinates/dimensions must be finite"
                        ))
                    } else {
                        let rendered = blocking::unblock(move || {
                            rnote_engine::mcp::render_html_artifact_at(
                                &html,
                                &css,
                                &js,
                                x,
                                y,
                                w,
                                h,
                                animated,
                                fps.unwrap_or(15),
                                duration_ms.unwrap_or(3000),
                            )
                        })
                        .await;
                        match rendered {
                            Ok(stroke) => match canvas_weak.upgrade() {
                                Some(canvas) => match canvas.try_engine_mut() {
                                    Ok(mut engine) => {
                                        rnote_engine::mcp::insert_rendered_stroke(
                                            &mut engine,
                                            stroke,
                                        )
                                    }
                                    Err(_) => {
                                        Err(anyhow::anyhow!("Canvas engine is currently busy"))
                                    }
                                },
                                None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                            },
                            Err(e) => Err(e),
                        }
                    }
                }
                rnote_engine::mcp::McpMutation::UpdateHtmlGraphic {
                    stroke_id,
                    html,
                    css,
                    js,
                    width,
                    height,
                    animated,
                    fps,
                    duration_ms,
                } => {
                    let spec = match canvas_weak.upgrade() {
                        Some(canvas) => match canvas.try_engine_ref() {
                            Ok(engine) => rnote_engine::mcp::prepare_update_html_graphic(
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
                            ),
                            Err(_) => Err(anyhow::anyhow!("Canvas engine is currently busy")),
                        },
                        None => Err(anyhow::anyhow!("Target canvas tab was closed")),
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
                            match rendered {
                                Ok(stroke) => match canvas_weak.upgrade() {
                                    Some(canvas) => match canvas.try_engine_mut() {
                                        Ok(mut engine) => {
                                            rnote_engine::mcp::replace_rendered_stroke(
                                                &mut engine,
                                                stroke_id,
                                                stroke,
                                            )
                                        }
                                        Err(_) => Err(anyhow::anyhow!(
                                            "Canvas engine is currently busy"
                                        )),
                                    },
                                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                                },
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
                rnote_engine::mcp::McpMutation::EditPage {
                    page_index,
                    target,
                    replacement,
                } => {
                    let plan_res = match canvas_weak.upgrade() {
                        Some(canvas) => match canvas.try_engine_ref() {
                            Ok(engine) => rnote_engine::mcp::apply_edit_page_target(
                                &engine,
                                page_index,
                                &target,
                                &replacement,
                            )
                            .and_then(|new_html| {
                                rnote_engine::page_html::prepare_page_html_sync(
                                    &engine,
                                    page_index,
                                    &new_html,
                                )
                            }),
                            Err(_) => Err(anyhow::anyhow!("Canvas engine is currently busy")),
                        },
                        None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                    };
                    match plan_res {
                        Ok(plan) => {
                            let rendered = blocking::unblock(move || {
                                let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                Ok::<_, anyhow::Error>((plan, arts))
                            })
                            .await;
                            match rendered {
                                Ok((plan, arts)) => match canvas_weak.upgrade() {
                                    Some(canvas) => match canvas.try_engine_mut() {
                                        Ok(mut engine) => {
                                            rnote_engine::page_html::commit_page_html_sync(
                                                &mut engine,
                                                plan,
                                                arts,
                                            )
                                        }
                                        Err(_) => Err(anyhow::anyhow!(
                                            "Canvas engine is currently busy"
                                        )),
                                    },
                                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                                },
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
                rnote_engine::mcp::McpMutation::WritePage { page_index, html } => {
                    let plan_res = match canvas_weak.upgrade() {
                        Some(canvas) => match canvas.try_engine_ref() {
                            Ok(engine) => rnote_engine::page_html::prepare_page_html_sync(
                                &engine,
                                page_index,
                                &html,
                            ),
                            Err(_) => Err(anyhow::anyhow!("Canvas engine is currently busy")),
                        },
                        None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                    };
                    match plan_res {
                        Ok(plan) => {
                            let rendered = blocking::unblock(move || {
                                let arts = rnote_engine::page_html::render_plan_artifacts(&plan)?;
                                Ok::<_, anyhow::Error>((plan, arts))
                            })
                            .await;
                            match rendered {
                                Ok((plan, arts)) => match canvas_weak.upgrade() {
                                    Some(canvas) => match canvas.try_engine_mut() {
                                        Ok(mut engine) => {
                                            rnote_engine::page_html::commit_page_html_sync(
                                                &mut engine,
                                                plan,
                                                arts,
                                            )
                                        }
                                        Err(_) => Err(anyhow::anyhow!(
                                            "Canvas engine is currently busy"
                                        )),
                                    },
                                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                                },
                                Err(e) => Err(e),
                            }
                        }
                        Err(e) => Err(e),
                    }
                }
                other => match canvas_weak.upgrade() {
                    Some(canvas) => match canvas.try_engine_mut() {
                        Ok(mut engine) => apply_mutation(&mut engine, other),
                        Err(_) => Err(anyhow::anyhow!("Canvas engine is currently busy")),
                    },
                    None => Err(anyhow::anyhow!("Target canvas tab was closed")),
                },
            };
            match outcome {
                Ok((res, widget_flags)) => {
                    if let Some(canvas) = canvas_weak.upgrade() {
                        canvas.emit_handle_widget_flags(widget_flags);
                        canvas.queue_draw();
                    }
                    McpIpcResponse::ok(res)
                }
                Err(e) => McpIpcResponse::err(format!("Mutation failed: {e}")),
            }
        }
        McpIpcRequest::ExecuteTool {
            tab_index,
            name,
            args,
        } => {
            let canvas = match resolve_tab(&app, tab_index) {
                Ok(c) => c,
                Err(e) => return McpIpcResponse::err(e),
            };
            let read_only_res = {
                let Ok(engine) = canvas.try_engine_ref() else {
                    return McpIpcResponse::err("Canvas engine is currently busy");
                };
                rnote_engine::mcp::execute_engine_tool_ref(&engine, &name, &args)
            };
            let outcome = if let Some(res) = read_only_res {
                res
            } else {
                let Ok(mut engine) = canvas.try_engine_mut() else {
                    return McpIpcResponse::err("Canvas engine is currently busy");
                };
                rnote_engine::mcp::execute_engine_tool(&mut engine, &name, &args)
            };
            match outcome {
                Ok((res, widget_flags)) => {
                    canvas.emit_handle_widget_flags(widget_flags);
                    McpIpcResponse::ok(res)
                }
                Err(e) => McpIpcResponse::err(format!("Tool execution failed: {e}")),
            }
        }
    }
}
