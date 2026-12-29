use serde_json::{json, Value};
use zerus_extension_contract::{compatibility, Error, Manifest, Preview, ACTIVITY_KINDS};

const EXAMPLE: &str = include_str!("../examples/widget.json");

fn sample() -> Value {
    serde_json::from_str(EXAMPLE).unwrap()
}

#[test]
fn independent_widget_slot_and_exact_grant_preserve_order_and_membership() {
    let package = Preview::parse(EXAMPLE).unwrap();
    package.verify().unwrap();
    assert_eq!(
        package.digest,
        "d73450bc814edc896b3ef7bbb7bb4e02c68272961b46828c34e4172c2dda3ce3"
    );
    let [slot] = &compatibility(EXAMPLE).unwrap()[..] else {
        panic!()
    };
    assert_eq!(
        (slot.slot, slot.required, slot.supported),
        ("session.widget/1", 0, 0)
    );
    for path in [
        "/placements",
        "/views",
        "/views/0/rows",
        "/views/0/rows/0/of",
        "/views/1/rows/0/count",
    ] {
        let mut reordered = sample();
        reordered["contributes"][0]["widget"]
            .pointer_mut(path)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert_ne!(
            Preview::parse(&reordered.to_string()).unwrap().digest,
            package.digest
        );
    }
    let mut invalid = sample();
    invalid["permissions"] = json!(["activity.groups.render/1"]);
    assert_eq!(
        Preview::for_catalog(&invalid.to_string()).unwrap_err(),
        Error::Permissions
    );
    let mut duplicate = sample();
    let mut item = duplicate["contributes"][0].clone();
    item["id"] = json!("another");
    duplicate["contributes"].as_array_mut().unwrap().push(item);
    assert_eq!(
        Preview::parse(&duplicate.to_string()).unwrap_err(),
        Error::Invalid
    );
}

#[test]
fn widget_is_required_only_for_counts_and_excludes_other_configuration() {
    let mut missing = sample();
    let widget = missing["contributes"][0]
        .as_object_mut()
        .unwrap()
        .remove("widget")
        .unwrap();
    assert_eq!(
        Preview::parse(&missing.to_string()).unwrap_err(),
        Error::Invalid
    );
    for (field, source) in [
        ("rules", include_str!("../examples/tool-outcomes.json")),
        ("workflow", include_str!("../examples/workflow.json")),
        ("engine", include_str!("../examples/studio.json")),
    ] {
        let mut other: Value = serde_json::from_str(source).unwrap();
        let mut bad = sample();
        bad["contributes"][0][field] = other["contributes"][0][field].clone();
        assert!(bad["contributes"][0][field].is_object());
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid
        );
        for value in [Value::Null, widget.clone()] {
            other["contributes"][0]["widget"] = value;
            let text = other.to_string();
            assert_eq!(Preview::for_catalog(&text).unwrap_err(), Error::Invalid);
            assert!(!serde_json::from_str::<Manifest>(&text)
                .is_ok_and(|manifest| manifest.digest().is_ok()));
        }
    }
    for key in ["widget", "title", "name", "label", "count", "of"] {
        let text = EXAMPLE.replacen(
            &format!("\"{key}\":"),
            &format!("\"{key}\": null, \"{key}\":"),
            1,
        );
        assert_eq!(Preview::parse(&text).unwrap_err(), Error::Invalid);
    }
}

#[test]
fn widget_text_uses_unicode_scalar_lengths_and_excludes_hidden_controls() {
    let mut input = sample();
    for path in ["/title", "/views/0/name", "/views/0/rows/0/label"] {
        let widget = &mut input["contributes"][0]["widget"];
        for (text, valid) in [
            ("🦉".repeat(64), true),
            ("A\u{a0}B".into(), true),
            ("🦉".repeat(65), false),
            ("".into(), false),
            (" ".into(), false),
            (" text".into(), false),
            ("text\u{3000}".into(), false),
        ]
        .into_iter()
        .chain(
            [
                '\0', '\n', '\u{7f}', '\u{85}', '\u{200b}', '\u{200f}', '\u{2028}', '\u{202e}',
                '\u{2060}', '\u{206f}', '\u{feff}',
            ]
            .map(|c| (format!("A{c}B"), false)),
        ) {
            *widget.pointer_mut(path).unwrap() = json!(text);
            let widget: zerus_extension_contract::Widget =
                serde_json::from_value(widget.clone()).unwrap();
            assert_eq!(widget.validate().is_ok(), valid, "{path} {text:?}");
        }
        *widget.pointer_mut(path).unwrap() = json!("New text");
    }
}

#[test]
fn bounds_are_per_view_and_row_and_only_a_superset_can_be_a_denominator() {
    let mut input = sample();
    let rows = |n| {
        (0..n).map(|i|json!({"label":format!("Row {i}"),"count":&ACTIVITY_KINDS[..8],"of":&ACTIVITY_KINDS[..8]})).collect::<Vec<_>>()
    };
    let views = |n| {
        (0..n)
            .map(|i| json!({"name":format!("View {i}"),"rows":rows(4)}))
            .collect::<Vec<_>>()
    };
    input["contributes"][0]["widget"]["views"] = json!(views(4));
    for placements in [
        json!(["tab"]),
        json!(["inspector"]),
        json!(["tab", "inspector"]),
    ] {
        input["contributes"][0]["widget"]["placements"] = placements;
        Preview::parse(&input.to_string()).unwrap();
    }
    for (path, value) in [
        ("", Value::Null),
        ("/placements", json!([])),
        ("/placements", json!(["tab", "tab"])),
        ("/placements", json!(["external"])),
        ("/views", json!([])),
        ("/views", json!(views(5))),
        ("/views/0/name", json!("View 1")),
        ("/views/0/rows", json!([])),
        ("/views/0/rows", json!(rows(5))),
        ("/views/0/rows/0/label", json!("Row 1")),
        ("/views/0/rows/0/of", json!(["UserPromptSubmit"])),
        ("/views/0/rows/0", json!(["Positional", ["Stop"]])),
    ] {
        let mut bad = input.clone();
        *bad["contributes"][0]["widget"].pointer_mut(path).unwrap() = value;
        assert!(Preview::parse(&bad.to_string()).is_err(), "{path}");
    }
    for path in ["", "/views/0", "/views/0/rows/0"] {
        let mut bad = sample();
        bad["contributes"][0]["widget"].pointer_mut(path).unwrap()["action"] = json!("command");
        assert_eq!(
            Preview::parse(&bad.to_string()).unwrap_err(),
            Error::Invalid
        );
    }
    for field in ["count", "of"] {
        for value in [
            Value::Null,
            json!([]),
            json!(["posttooluse"]),
            json!(["PostToolUseFailure", "PostToolUseFailure"]),
            json!(&ACTIVITY_KINDS[..9]),
        ] {
            let mut bad = sample();
            bad["contributes"][0]["widget"]["views"][0]["rows"][0][field] = value;
            assert!(Preview::for_catalog(&bad.to_string()).is_err(), "{field}");
        }
    }
}
