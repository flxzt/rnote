// Imports
use super::RnCanvas;
use crate::RnAppWindow;
use futures::channel::oneshot;
use gtk4::{gio, glib, prelude::*, subclass::prelude::ObjectSubclassIsExt};
use p2d::math::Vector2;
use rnote_compose::ext::Vector2Ext;
use rnote_engine::WidgetFlags;
use rnote_engine::engine::export::{DocExportPrefs, DocPagesExportPrefs, SelectionExportPrefs};
use rnote_engine::engine::{EngineSnapshot, StrokeContent};
use rnote_engine::strokes::Stroke;
use rnote_engine::strokes::resize::ImageSizeOption;
use std::fs;
use std::ops::Range;
use std::path::Path;
use tracing::{debug, error};

struct SaveInProgressGuard {
    canvas: glib::WeakRef<RnCanvas>,
    clear_expect_write: bool,
}

impl SaveInProgressGuard {
    fn new(canvas: &RnCanvas, clear_expect_write: bool) -> Self {
        Self {
            canvas: canvas.downgrade(),
            clear_expect_write,
        }
    }

    fn disarm(&mut self) {
        self.clear_expect_write = false;
        self.canvas = glib::WeakRef::new();
    }
}

impl Drop for SaveInProgressGuard {
    fn drop(&mut self) {
        if let Some(canvas) = self.canvas.upgrade() {
            canvas.set_save_in_progress(false);
            if self.clear_expect_write {
                canvas.set_output_file_expect_write(false);
            }
        }
    }
}

impl RnCanvas {
    /// Load the bytes of a `.rnote` file and imports it into the engine.
    ///
    /// `file_path` is optional but needs to be supplied when the origin file should be tracked.
    ///
    /// The function returns `WidgetFlags` instead of emitting the `handle_signal_flags` signal, because a signal
    /// handler might not yet be connected when this function is called.
    pub(crate) async fn load_in_rnote_bytes<P>(
        &self,
        bytes: Vec<u8>,
        file_path: Option<P>,
    ) -> anyhow::Result<WidgetFlags>
    where
        P: AsRef<Path>,
    {
        let engine_snapshot = EngineSnapshot::load_from_rnote_bytes(bytes).await?;
        let mut widget_flags = {
            let mut engine = self
                .try_engine_mut()
                .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?;
            let flags = engine.load_snapshot(engine_snapshot);
            flags | engine.set_scale_factor(self.scale_factor() as f64)
        };
        let _ = &mut widget_flags;

        self.set_output_file(file_path.map(gio::File::for_path));
        self.dismiss_output_file_modified_toast();
        self.set_unsaved_changes(false);
        self.set_empty(false);

        Ok(widget_flags)
    }

    /// Reload the engine from the file that is set as origin file.
    ///
    /// If the origin file is set to None, this does nothing and returns an error.
    pub(crate) async fn reload_from_disk(&self) -> anyhow::Result<()> {
        let Some(output_file) = self.output_file() else {
            return Err(anyhow::anyhow!(
                "Failed to reload file from disk, no file path saved."
            ));
        };
        let (bytes, _) = output_file.load_bytes_future().await?;
        let widget_flags = self
            .load_in_rnote_bytes(bytes.to_vec(), output_file.path())
            .await?;
        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    pub(crate) async fn load_in_xopp_bytes(
        &self,
        appwindow: &RnAppWindow,
        bytes: Vec<u8>,
    ) -> anyhow::Result<()> {
        let xopp_import_prefs = appwindow
            .engine_config()
            .read()
            .import_prefs
            .xopp_import_prefs;
        let engine_snapshot =
            EngineSnapshot::load_from_xopp_bytes(bytes, xopp_import_prefs).await?;
        let widget_flags = {
            let mut engine = self
                .try_engine_mut()
                .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?;
            engine.load_snapshot(engine_snapshot)
                | engine.set_scale_factor(self.scale_factor() as f64)
        };
        self.emit_handle_widget_flags(widget_flags);

        self.set_output_file(None);
        self.set_unsaved_changes(true);
        self.set_empty(false);
        Ok(())
    }

    /// Loads in bytes from a vector image and imports it.
    ///
    /// `target_pos` is in coordinate space of the doc.
    pub(crate) async fn load_in_vectorimage_bytes(
        &self,
        bytes: Vec<u8>,
        target_pos: Option<Vector2>,
        respect_borders: bool,
    ) -> anyhow::Result<()> {
        let pos = self.determine_stroke_import_pos(target_pos);

        // Splitting the import operation into two parts: a receiver that gets awaited with the content, and
        // the blocking import avoids borrowing the entire engine RefCell while awaiting the content, avoiding panics.
        let vectorimage_receiver =
            self.engine_mut()
                .generate_vectorimage_from_bytes(pos, bytes, respect_borders);
        let vectorimage = vectorimage_receiver.await??;
        let widget_flags = self
            .try_engine_mut()
            .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?
            .import_generated_content(vec![(Stroke::VectorImage(vectorimage), None)], false);

        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    /// Loads in bytes from a bitmap image and imports it.
    ///
    /// `target_pos` is in coordinate space of the doc.
    pub(crate) async fn load_in_bitmapimage_bytes(
        &self,
        bytes: Vec<u8>,
        target_pos: Option<Vector2>,
        respect_borders: bool,
    ) -> anyhow::Result<()> {
        let pos = self.determine_stroke_import_pos(target_pos);

        let bitmapimage_receiver =
            self.engine_mut()
                .generate_bitmapimage_from_bytes(pos, bytes, respect_borders);
        let bitmapimage = bitmapimage_receiver.await??;
        let widget_flags = self
            .try_engine_mut()
            .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?
            .import_generated_content(vec![(Stroke::BitmapImage(bitmapimage), None)], false);

        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    /// Loads in bytes from a pdf and imports it.
    ///
    /// `target_pos` is in coordinate space of the doc.
    pub(crate) async fn load_in_pdf_bytes(
        &self,
        appwindow: &RnAppWindow,
        bytes: Vec<u8>,
        target_pos: Option<Vector2>,
        page_range: Option<Range<usize>>,
        password: Option<String>,
    ) -> anyhow::Result<()> {
        let pos = self.determine_stroke_import_pos(target_pos);
        let adjust_document = appwindow
            .engine_config()
            .read()
            .import_prefs
            .pdf_import_prefs
            .adjust_document;

        let strokes_receiver = self
            .engine_mut()
            .generate_pdf_pages_from_bytes(bytes, pos, page_range, password);
        let strokes = strokes_receiver.await??;
        let widget_flags = self
            .try_engine_mut()
            .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?
            .import_generated_content(strokes, adjust_document);

        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    /// Imports a text.
    ///
    /// `target_pos` is in coordinate space of the doc.
    pub(crate) fn load_in_text(
        &self,
        text: String,
        target_pos: Option<Vector2>,
    ) -> anyhow::Result<()> {
        let pos = self.determine_stroke_import_pos(target_pos);

        let widget_flags = self.engine_mut().insert_text(text, Some(pos));

        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    /// Deserializes the stroke content and inserts it into the engine.
    ///
    /// The data is usually coming from the clipboard, drop source, etc.
    pub(crate) async fn insert_stroke_content(
        &self,
        json_string: String,
        resize_option: ImageSizeOption,
        target_pos: Option<Vector2>,
    ) -> anyhow::Result<()> {
        let (oneshot_sender, oneshot_receiver) =
            oneshot::channel::<anyhow::Result<StrokeContent>>();
        let pos = self.determine_stroke_import_pos(target_pos);

        rayon::spawn(move || {
            let result = || -> Result<StrokeContent, anyhow::Error> {
                Ok(serde_json::from_str(&json_string)?)
            };
            if oneshot_sender.send(result()).is_err() {
                error!(
                    "Sending result to receiver while inserting stroke content failed. Receiver already dropped."
                );
            }
        });
        let content = oneshot_receiver.await??;
        let widget_flags = self
            .try_engine_mut()
            .map_err(|_| anyhow::anyhow!("Canvas engine is currently busy"))?
            .insert_stroke_content(content, pos, resize_option);

        self.emit_handle_widget_flags(widget_flags);
        Ok(())
    }

    /// Inserts an already-deserialized StrokeContent at the given position.
    /// Used for pasting stickers.
    pub(crate) fn paste_stroke_content(&self, content: StrokeContent, target_pos: Vector2) {
        let widget_flags = self.engine_mut().insert_stroke_content(
            content,
            target_pos,
            ImageSizeOption::RespectOriginalSize,
        );

        self.emit_handle_widget_flags(widget_flags);
    }

    /// Saves the document as draft to the given app cache directory.
    ///
    /// Returns:
    /// - `Ok(true)` if saving was successful
    /// - `Ok(false)` if a save was already in progress (and thus this function didn't do anything)
    /// - `Err(e)` when saving failed in any way
    #[tracing::instrument(skip_all, fields(app_cache_dir))]
    pub(crate) async fn save_draft(&self) -> anyhow::Result<bool> {
        let drafts_dir = crate::env::drafts_dir()?;
        let draft_name = self.draft_file_name();
        let draft_file = drafts_dir.join(&draft_name);

        if self.save_in_progress() {
            debug!("Saving draft is already in progress, skipping..");
            return Ok(false);
        }
        self.set_save_in_progress(true);
        let mut save_guard = SaveInProgressGuard::new(self, false);
        debug!("Saving draft to '{}'..", drafts_dir.display());

        let rnote_bytes_receiver = self.engine_ref().save_as_rnote_bytes(draft_name);
        let file_write_operation = async {
            let bytes = rnote_bytes_receiver.await??;
            crate::utils::atomic_save_to_file_future(&draft_file, bytes).await
        };

        if let Err(err) = file_write_operation.await {
            debug!("Saving draft aborted");
            return Err(err);
        }
        debug!("Saving draft has finished successfully");
        save_guard.disarm();
        self.set_save_in_progress(false);

        Ok(true)
    }

    /// Discard the document draft, if present.
    #[tracing::instrument(skip_all, fields(app_cache_dir))]
    pub(crate) fn discard_draft(&self) -> anyhow::Result<bool> {
        let drafts_dir = crate::env::drafts_dir()?;
        let draft_name = self.draft_file_name();
        let draft_file = drafts_dir.join(&draft_name);
        if !draft_file.exists() {
            debug!(
                "Unable to discard draft, '{}' not found.",
                draft_file.display()
            );
            return Ok(false);
        }
        debug!("Discarding draft '{}'..", draft_file.display());

        fs::remove_file(&draft_file)?;

        debug!("Discarded draft '{}'", draft_file.display());

        Ok(true)
    }

    /// Saves the document to the given file.
    ///
    /// Returns:
    /// - `Ok(true)` if saving was successful
    /// - `Ok(false)` if a save was already in progress (and thus this function didn't do anything)
    /// - `Err(e)` when saving failed in any way
    #[tracing::instrument(skip_all, fields(path = format!("{:?}", file.path())))]
    pub(crate) async fn save_document_to_file(&self, file: &gio::File) -> anyhow::Result<bool> {
        let filepath = file
            .path()
            .ok_or_else(|| anyhow::anyhow!("Could not get a path for file: `{file:?}`."))?;

        if self.save_in_progress() {
            debug!("Saving document is already in progress, skipping..");
            return Ok(false);
        }
        self.set_save_in_progress(true);
        let mut save_guard = SaveInProgressGuard::new(self, true);
        debug!("Saving document to {}..", filepath.display());

        let basename = file
            .basename()
            .ok_or_else(|| anyhow::anyhow!("Could not retrieve basename for file: `{file:?}`."))?;
        let rnote_bytes_receiver = self
            .engine_ref()
            .save_as_rnote_bytes(basename.to_string_lossy().to_string());

        let mut skip_set_output_file = false;
        if let Some(output_filepath) = self.output_file().and_then(|f| f.path())
            && crate::utils::paths_abs_eq(output_filepath, &filepath).unwrap_or(false)
        {
            skip_set_output_file = true;
        }

        self.dismiss_output_file_modified_toast();

        let expected_write_gen = self
            .imp()
            .output_file_expect_write_gen
            .get()
            .wrapping_add(1);
        self.imp()
            .output_file_expect_write_gen
            .set(expected_write_gen);

        let file_write_operation = async {
            let bytes = rnote_bytes_receiver.await??;
            // The `output_file_expect_write` should theoretically be reset to `false` by the file watcher later.
            self.set_output_file_expect_write(true);
            crate::utils::atomic_save_to_file_future(&filepath, bytes).await
        };

        if let Err(err) = file_write_operation.await {
            debug!("Saving document aborted");
            return Err(err);
        }

        debug!("Saving document has finished successfully");
        save_guard.disarm();

        if !skip_set_output_file {
            // We only create/replace the file watcher once we are sure the file was successfully saved.
            self.set_output_file(Some(file.to_owned()));
            // Required, otherwise `output_file_expect_write` will be stuck on true after saving for the
            // first time or saving as another filename, until the subsequent save at least.
            self.set_output_file_expect_write(false);
        } else {
            // Atomic save uses rename, so Access(Close(Write)) may never fire on `filepath`.
            // Clear `output_file_expect_write` after a short grace window so future external changes are detected,
            // guarded by `output_file_expect_write_gen` so a newer save isn't cleared prematurely.
            let canvas_weak = self.downgrade();
            glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                if let Some(canvas) = canvas_weak.upgrade()
                    && canvas.imp().output_file_expect_write_gen.get() == expected_write_gen
                {
                    canvas.set_output_file_expect_write(false);
                }
            });
        }
        self.set_unsaved_changes(false);
        self.set_save_in_progress(false);
        if let Err(err) = self.discard_draft() {
            error!(
                "Document draft '{}' could not be discarded: {err}",
                self.draft_file_name()
            );
        };

        Ok(true)
    }

    pub(crate) async fn export_doc(
        &self,
        file: &gio::File,
        title: String,
        export_prefs_override: Option<DocExportPrefs>,
    ) -> anyhow::Result<()> {
        let export_bytes = self.engine_ref().export_doc(title, export_prefs_override);

        crate::utils::create_replace_file_future(export_bytes.await??, file).await?;

        self.set_last_export_dir(file.parent());

        Ok(())
    }

    /// Exports document pages
    /// `file_stem_name`: the stem name of the created files. This is extended by an enumeration of the page number and
    /// file extension overwrites existing files with the same name!
    pub(crate) async fn export_doc_pages(
        &self,
        appwindow: &RnAppWindow,
        dir: &gio::File,
        file_stem_name: String,
        export_prefs_override: Option<DocPagesExportPrefs>,
    ) -> anyhow::Result<()> {
        let info = dir
            .query_info_future(
                gio::FILE_ATTRIBUTE_STANDARD_TYPE,
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await?;
        if info.file_type() != gio::FileType::Directory {
            return Err(anyhow::anyhow!(
                "Supplied target file `{dir:?}` is not a directory."
            ));
        }
        let export_prefs = export_prefs_override.unwrap_or(
            appwindow
                .engine_config()
                .read()
                .export_prefs
                .doc_pages_export_prefs,
        );
        let file_ext = export_prefs.export_format.file_ext();

        let export_bytes_recv = self.engine_ref().export_doc_pages(export_prefs_override);
        let export_bytes = export_bytes_recv.await??;

        for (i, page_bytes) in export_bytes.into_iter().enumerate() {
            crate::utils::create_replace_file_future(
                page_bytes,
                &dir.child(
                    &(rnote_engine::utils::doc_pages_files_names(file_stem_name.clone(), i + 1)
                        + "."
                        + &file_ext),
                ),
            )
            .await?;
        }

        self.set_last_export_dir(Some(dir.clone()));

        Ok(())
    }

    pub(crate) async fn export_selection(
        &self,
        file: &gio::File,
        export_prefs_override: Option<SelectionExportPrefs>,
    ) -> anyhow::Result<()> {
        let export_bytes = self.engine_ref().export_selection(export_prefs_override);

        if let Some(export_bytes) = export_bytes.await?? {
            crate::utils::create_replace_file_future(export_bytes, file).await?;
        }

        self.set_last_export_dir(file.parent());

        Ok(())
    }

    /// exports and writes the engine state as json into the file.
    /// Only for debugging!
    pub(crate) async fn export_engine_state(&self, file: &gio::File) -> anyhow::Result<()> {
        let exported_engine_state = self.engine_ref().export_state_as_json()?;

        crate::utils::create_replace_file_future(exported_engine_state.into_bytes(), file).await?;

        self.set_last_export_dir(file.parent());

        Ok(())
    }

    fn determine_stroke_import_pos(&self, target_pos: Option<Vector2>) -> Vector2 {
        target_pos.unwrap_or_else(|| {
            self.engine_ref()
                .camera
                .transform()
                .inverse()
                .transform_point2(Stroke::IMPORT_OFFSET_DEFAULT)
                .maxs(&Vector2::new(
                    self.engine_ref().document.x,
                    self.engine_ref().document.y,
                ))
        })
    }
}
