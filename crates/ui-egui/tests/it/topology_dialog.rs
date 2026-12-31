//! Smoke test for the floating Topology Clean & Build pop-up dialog.

use cadcraft_engine::Session;
use cadcraft_ui_egui::{CadApp, Services, dialogs};
use egui::vec2;
use egui_kittest::Harness;

#[test]
fn topoclean_command_opens_floating_dialog_and_renders() {
    let mut app = CadApp::new(Session::new(), Services::default());
    assert!(app.cmdline("TOPOCLEAN").is_none());
    assert_eq!(app.ui.dialog.as_deref(), Some("topology"));

    let mut harness = Harness::builder()
        .with_context_setup(cadcraft_ui_egui::framework::install_headless)
        .with_size(vec2(1024.0, 768.0))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut CadApp| {
                let ctx = ui.ctx().clone();
                dialogs::show(app, &ctx);
            },
            app,
        );
    harness.run();
    assert_eq!(harness.state().ui.dialog.as_deref(), Some("topology"));
}
