mod common;

use common::{act, click, has, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};
use rustsuite_core::proxy::CertificateActions as Ca;
use rustsuite_proxy::listeners_panel::ListenersPanel;
use rustsuite_ui::testing;

/// Presses the last `text` drawn, the dialog's, then lets what it started finish.
fn press(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    act(cx, w, |window, cx| click(window, cx, text, usize::MAX));
}

fn shows(cx: &mut TestAppContext, w: AnyWindowHandle, all: &[&str]) {
    act(cx, w, |window, cx| {
        for t in all {
            assert!(has(window, cx, t), "{t:?} is missing from {:?}", shown(window, cx));
        }
    });
}

#[gpui_kit::test]
fn the_import_export_pages_check_what_they_are_given(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let (w, _) = testing::open(cx, size(px(1280.), px(800.)), |window, cx| cx.new(|cx| ListenersPanel::new(&ctx, &server, window, cx)));

    press(cx, w, "Import / export CA certificate");
    let mut first = vec![Ca::TITLE, Ca::INTRO, Ca::EXPORT_HEADING, Ca::IMPORT_HEADING, "Next", "Cancel"];
    first.extend(Ca::LABELS);
    shows(cx, w, &first);

    // Nothing chosen: the same page again.
    press(cx, w, "Next");
    shows(cx, w, &[Ca::INTRO]);

    // The keystore export needs a password; Back returns to the first page, which keeps the choice.
    press(cx, w, Ca::LABELS[2]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::STORE_PASSWORD_LABEL, "Next", "Back"]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::PASSWORD_REQUIRED]);
    press(cx, w, "OK");
    shows(cx, w, &[Ca::STORE_PASSWORD_LABEL]);
    press(cx, w, "Back");
    shows(cx, w, &[Ca::INTRO]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::STORE_PASSWORD_LABEL]);
    press(cx, w, "Back");

    press(cx, w, Ca::LABELS[3]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::CERTIFICATE_FILE_PROMPT, Ca::KEY_FILE_PROMPT, Ca::SELECT_FILE]);
    act(cx, w, |window, cx| type_into(window, cx, "ca-cert-file", "ca.der"));
    press(cx, w, "Next");
    shows(cx, w, &[Ca::BOTH_FILES_REQUIRED]);
    press(cx, w, "OK");
    shows(cx, w, &[Ca::KEY_FILE_PROMPT]);
    press(cx, w, "Back");

    press(cx, w, Ca::LABELS[4]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::STORE_FILE_PROMPT, Ca::PASSWORD_LABEL]);
    press(cx, w, "Next");
    shows(cx, w, &[Ca::FILE_REQUIRED]);
    press(cx, w, "OK");
    act(cx, w, |window, cx| type_into(window, cx, "ca-store-file", "ca.p12"));
    press(cx, w, "Next");
    shows(cx, w, &[Ca::PASSWORD_REQUIRED]);
    press(cx, w, "OK");
    press(cx, w, "Back");

    press(cx, w, "Cancel");
    act(cx, w, |window, cx| assert!(!has(window, cx, Ca::INTRO)));
    assert!(server.ca().store_path().exists(), "nothing was imported");
}

#[gpui_kit::test]
fn regenerating_is_confirmed_first(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let (w, _) = testing::open(cx, size(px(1280.), px(800.)), |window, cx| cx.new(|cx| ListenersPanel::new(&ctx, &server, window, cx)));
    let store = server.ca().store_path().to_path_buf();
    assert!(store.exists());

    press(cx, w, "Regenerate CA certificate");
    shows(cx, w, &["Generate a new CA certificate?", "OK", "Cancel"]);
    press(cx, w, "Cancel");
    assert!(store.exists(), "cancelled");

    press(cx, w, "Regenerate CA certificate");
    press(cx, w, "OK");
    act(cx, w, |window, cx| {
        assert!(shown(window, cx).iter().any(|t| t.starts_with("The CA store has been removed.")), "{:?}", shown(window, cx));
    });
    assert!(!store.exists(), "the store went, for a new authority at the next start");
}
