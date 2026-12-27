use fb_ui::{AccessibilityTree, ContrastMode, MotionPolicy, SemanticNode, SemanticRole, UiScale};

#[test]
fn keyboard_focus_follows_declared_order_and_skips_unavailable_nodes() {
    let mut tree = AccessibilityTree::new(
        ContrastMode::Standard,
        UiScale::new(100).unwrap(),
        MotionPolicy::default(),
    );
    tree.replace_nodes(vec![
        SemanticNode::button("capture", "截图"),
        SemanticNode::button("translate", "截图翻译").disabled(),
        SemanticNode::button("settings", "设置"),
    ]);
    assert_eq!(tree.focused_id(), Some("capture"));
    assert_eq!(tree.focus_next(), Some("settings"));
    assert_eq!(tree.focus_previous(), Some("capture"));
    assert!(tree.has_visible_focus());
}

#[test]
fn semantics_expose_label_value_unit_and_status_without_color_dependency() {
    let node = SemanticNode::status_node("gpu", "GPU", "64", Some("%"), "可用");
    assert_eq!(node.role(), SemanticRole::Status);
    assert_eq!(node.accessible_name(), "GPU");
    assert_eq!(node.accessible_value(), "64%");
    assert_eq!(node.status_text(), Some("可用"));
}

#[test]
fn high_contrast_theme_is_explicit() {
    let tree = AccessibilityTree::new(
        ContrastMode::High,
        UiScale::new(100).unwrap(),
        MotionPolicy::default(),
    );
    assert!(tree.is_high_contrast());
    let palette = tree.palette();
    assert!(palette.text_contrast_ratio() >= 7.0);
    assert!(palette.control_contrast_ratio() >= 4.5);
}

#[test]
fn two_hundred_percent_scale_rounds_up_layout_without_clipping() {
    let scale = UiScale::new(200).unwrap();
    assert_eq!(scale.percent(), 200);
    assert_eq!(scale.scale_length(101), 202);
    let fitted = scale.fit_width(300, 500);
    assert_eq!(fitted, 150);
}

#[test]
fn reduced_motion_removes_rebound_and_sampling_is_not_announced_each_second() {
    let motion = MotionPolicy::reduced_motion();
    assert!(!motion.allows_rebound());
    assert!(motion.transition_ms() <= 120);

    let mut tree =
        AccessibilityTree::new(ContrastMode::Standard, UiScale::new(100).unwrap(), motion);
    tree.announce_status("translation", "翻译完成");
    tree.announce_sample("gpu", "64%");
    tree.announce_sample("gpu", "65%");
    assert_eq!(tree.drain_announcements(), vec!["翻译完成"]);
}
