use fb_core::{RectPx, Revision};
use fb_image::{
    AnnotationKind, EditError, EditorSession, InvalidationReason, MaskColor, PixelExtent,
};

fn session() -> EditorSession {
    let pixels = vec![
        10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
    ];
    EditorSession::new(
        PixelExtent::new(2, 2),
        pixels,
        RectPx::new(0, 0, 2, 2),
        Revision::new(3),
    )
    .unwrap()
}

#[test]
fn selecting_a_crop_replaces_the_active_pixels_and_bumps_revision() {
    let mut editor = session();
    let before = editor.revision();
    editor
        .select_crop(RectPx::new(1, 1, 1, 1))
        .expect("selection should be applied to the owned pixels");
    assert_eq!(editor.crop(), RectPx::new(1, 1, 1, 1));
    assert_eq!(
        editor.masked_crop().unwrap().extent(),
        PixelExtent::new(1, 1)
    );
    assert!(editor.revision() > before);
}

#[test]
fn occlusion_is_flat_opaque_and_masked_crop_is_compact() {
    let mut editor = session();
    let revision = editor.revision();
    editor
        .add_occlusion(RectPx::new(0, 0, 1, 1), MaskColor::new(1, 2, 3))
        .unwrap();
    let masked = editor.masked_crop().unwrap();
    assert_eq!(masked.extent(), PixelExtent::new(2, 2));
    assert_eq!(&masked.rgba8()[..4], &[1, 2, 3, 255]);
    assert_ne!(editor.revision(), revision);
    assert!(editor.language_result().is_none());
}

#[test]
fn shapes_text_and_history_are_versioned() {
    let mut editor = session();
    let first = editor.add_annotation(AnnotationKind::Rectangle, RectPx::new(0, 0, 1, 1));
    let second = editor.add_annotation(
        AnnotationKind::Text("hello".into()),
        RectPx::new(0, 0, 1, 1),
    );
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(editor.annotations().len(), 2);
    editor.undo().unwrap();
    assert_eq!(editor.annotations().len(), 1);
    editor.redo().unwrap();
    assert_eq!(editor.annotations().len(), 2);
    assert!(
        editor
            .add_annotation(AnnotationKind::Arrow, RectPx::new(0, 0, 1, 1))
            .is_ok()
    );
    assert!(editor.redo().is_err());
}

#[test]
fn old_language_result_cannot_commit_after_edit() {
    let mut editor = session();
    let token = editor.revision();
    editor.accept_language_result(token, "old").unwrap();
    assert_eq!(editor.language_result().unwrap().text(), "old");
    editor
        .add_occlusion(RectPx::new(0, 0, 1, 1), MaskColor::new(0, 0, 0))
        .unwrap();
    assert!(matches!(
        editor.accept_language_result(token, "late"),
        Err(EditError::StaleRevision { .. })
    ));
    assert!(editor.language_result().is_none());
}

#[test]
fn zero_area_and_cancel_clear_editable_pixels() {
    let editor = EditorSession::new(
        PixelExtent::new(2, 2),
        vec![0; 16],
        RectPx::new(0, 0, 0, 2),
        Revision::new(1),
    );
    assert!(matches!(editor, Err(EditError::ZeroAreaSelection)));
    let mut editor = session();
    editor.cancel(InvalidationReason::UserCancelled);
    assert!(matches!(editor.masked_crop(), Err(EditError::Cancelled)));
}

#[test]
fn editor_reduces_source_to_selected_crop() {
    let editor = EditorSession::new(
        PixelExtent::new(2, 2),
        vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ],
        RectPx::new(1, 1, 1, 1),
        Revision::new(4),
    )
    .unwrap();
    let masked = editor.masked_crop().unwrap();
    assert_eq!(masked.extent(), PixelExtent::new(1, 1));
    assert_eq!(masked.rgba8(), &[100, 110, 120, 255]);
}
