use crate::web_config::{
    base_from_files, check, contains, described_line, effective, look, look_of, looks_live, merge,
    registry, resolve_file, validate, Look, LAYERS,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn config_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../config/web")
}

fn read(path: PathBuf) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("config file")).expect("config JSON")
}

/// The real app files, exactly as the server reads them.
fn real_base() -> Value {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(config_root().join("chat")).expect("chat folder") {
        let path = entry.expect("entry").path();
        let name = path
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        if name.ends_with(".json") {
            files.insert(name, read(path));
        }
    }
    let styles = read(config_root().join("styles.json"));
    base_from_files(files, styles["styles"].clone())
}

/// The real app files with the few values the resolution tests compare set here: the files are
/// live and may be changed on the server.
fn fixed_base() -> Value {
    let mut base = real_base();
    let files = &mut base["files"];
    let messages = &mut files["chat-messages.json"];
    messages["common"]["padding_top_px"] = json!(24);
    messages["common"]["user"]["max_width_pct"] = json!(80);
    messages["common"]["user"]["surface"]["fill"] = json!("tint_strong");
    messages["desktop"] = json!({});
    messages["mobile"] = json!({"padding_top_px": 72});
    let footer = &mut files["chat-footer.json"];
    footer["common"]["controls"]["input"]["enter_behavior"] = json!("auto");
    footer["desktop"] = json!({});
    let widget = &mut files["chat-widget.json"];
    widget["common"]["layout"] = json!("floating");
    widget["common"]["window"]["width"] = json!(440);
    widget["common"]["panel"]["width"] = json!(400);
    widget["common"]["launcher"]["accent"] = json!("#4f46e5");
    widget["common"]["launcher"]["mode"] = json!("button");
    widget["common"]["launcher"]["corner_buttons"]["top_left"]["type"] = json!("sessions");
    widget["desktop"] = json!({});
    widget["widget"] = json!({});
    base
}

const PICTURE: &str = "/chat-images/agent-1/0123456789abcdef0123456789abcdef.webp";

fn refusal(overlay: &Value) -> String {
    check(&real_base(), overlay)
        .expect_err("overlay should be refused")
        .to_string()
}

#[test]
fn components_lists_name_only_keys_the_file_has() {
    let base = real_base();
    let components = registry(&base).expect("registry");
    for expected in [
        "composer",
        "controls",
        "bubble.user",
        "bubble.agent",
        "header",
        "frame",
        "widget.layout",
        "widget.window",
        "widget.launcher",
    ] {
        assert!(
            components.contains_key(expected),
            "missing component {expected}"
        );
    }
    for (name, component) in &components {
        let document = &base["files"][&component.file];
        for key in &component.keys {
            assert!(
                LAYERS
                    .iter()
                    .any(|layer| document[layer].get(key).is_some()),
                "{name} lists {key}, which {} has in no layer",
                component.file
            );
        }
    }
}

#[test]
fn a_component_name_belongs_to_one_file() {
    let base = base_from_files(
        BTreeMap::from([
            ("a.json".to_owned(), json!({"components": {"x": ["k"]}})),
            ("b.json".to_owned(), json!({"components": {"x": ["k"]}})),
        ]),
        json!({}),
    );
    assert!(registry(&base)
        .unwrap_err()
        .to_string()
        .contains("declared twice"));
}

#[test]
fn valid_overlays_pass() {
    let base = real_base();
    let pair = json!({"light": "#2563eb", "dark": "#1c1c1c"});
    let valid = [
        json!({}),
        json!({"composer": {"common": {"surface": {
            "style": "glass", "fill": pair, "fill_alpha": 0.55,
            "ink": {"light": "#ffffff", "dark": "rgb(255, 255, 255)"}}}}}),
        json!({"styles": {"agent_glass": {"border": "line", "backdrop": {"blur_px": 18},
                "radius_px": 14, "elevation": 2}},
            "composer": {"mobile": {"surface": {"style": "agent_glass", "fill": "accent", "ink": "auto"}}}}),
        json!({"bubble.user": {"common": {"user": {"max_width_pct": 70,
            "surface": {"fill": "accent_soft", "ink": "theme", "radius_px": "pill"}}}}}),
        json!({"bubble.agent": {"desktop": {"agent": {"surface": {"fill": {"$none": true}}}}}}),
        json!({"controls": {"common": {"controls": {"input": {"placeholder": "Ask me anything"}}}}}),
        // A control the rows place but `controls` does not describe: surfaces only.
        json!({"controls": {"common": {"controls": {"send": {"surface": {"fill": "accent", "ink": "auto"}}}}}}),
        // An unknown control id is dropped when resolved, not refused.
        json!({"controls": {"common": {"controls": {"ghost": {"surface": {"fill": "tint"}}}}}}),
        json!({"header": {"mobile": {"controls": {"sidebar": {"surface": {"fill": "tint_2", "border": "hairline"}}}}}}),
        json!({"header": {"widget": {"rows": [
            {"left": ["window-grip"], "center": [], "right": ["session-title", "window-minimize", "window-close"]},
            {"left": [], "center": [], "right": [], "surface": {"fill": "tint"}}]}}}),
        json!({"header": {"common": {
            "band": {"surface": {"fill": {"light": "#ffd6e5", "dark": "#3a1f2b"}, "padding_px": 8}, "gap_px": 4},
            "divider": {"surface": {"border_width_px": 2, "border_style": "solid",
                "border_tone": {"light": "#121212", "dark": "#f5f5f5"}}, "inset_px": 12},
            "title": {"font": "space-grotesk", "weight": 800, "size_px": 15, "letter_spacing_em": 0.04, "uppercase": true, "align": "center"},
            "buttons": {"style": "outline", "radius_px": 4},
            "controls": {"agent-name": {"subtitle": "Replies in minutes", "dot": true},
                "agent-avatar": {"corners": "rounded", "size_px": 32}},
            "rows": [{"left": ["agent-avatar"], "center": ["agent-name"], "right": ["window-close"]}]}}}),
        json!({"composer": {"common": {
            "compact": {"rows": {"1": {"left": ["chat-options"], "center": ["input"], "right": ["send"]}}},
            "primary": {
                "rows": {"1": {"left": [], "center": ["input"], "right": []},
                    "2": {"left": [], "center": [], "right": ["mic"]}},
                "left": {"rows": {"1": ["chat-options"]}, "align": "bottom", "fold": true},
                "right": {"rows": {"1": ["send"]}, "surface": {"fill": "accent", "ink": "auto"}},
                "above": {"rows": {"1": {"controls": ["mode", "models"], "wrap": "scroll", "align": "center"}}},
                "below": {"rows": {"1": {"controls": ["context-summary"], "align": "end"}}}}},
            "mobile": {"idle": {"rows": {"1": {"left": [], "center": ["input"], "right": ["send"]}}}}},
            "controls": {"common": {"controls": {"chat-options": {"icon": "plus", "context_ring": false}}}}}),
        json!({"composer": {"common": {"bar_shape": "docked",
                "divider": {"surface": {"border_width_px": 2, "border_style": "solid",
                    "border_tone": {"light": "#121212", "dark": "#f5f5f5"}}, "inset_px": 0},
                "buttons": {"style": "solid", "radius_px": 4}}},
            "controls": {"common": {"controls": {
                "send": {"content": "text", "text": "Send", "icon": "plane",
                    "surface": {"fill": {"light": "#121212", "dark": "#f5f5f5"}, "ink": "auto", "radius_px": 2}},
                "stop": {"icon": "octagon"},
                "attach": {"content": "text", "text": "Photo"},
                "input": {"field_style": "filled", "font": "space-grotesk",
                    "surface": {"fill": {"light": "#f6f6f6", "dark": "#222222"}, "radius_px": 2}}}}},
            "chips": {"common": {"chips": {"font": "lexend", "weight": 500,
                "surface": {"fill": {"light": "#ebe5ff", "dark": "#2a1d5c"}, "ink": "auto"}}}}}),
        json!({"frame": {"common": {"surface": {"style": "raised", "fill": "elev", "height_px": 120, "padding_px": 8}}}}),
        json!({"frame": {"desktop": {"surface": {"fill": {"light": "#ffffff", "dark": "elev"}, "radius_px": 16,
            "margin_px": [8, 8, 8, 0], "border_tone": {"light": "#121212", "dark": "#f5f5f5"},
            "border_width_px": 2, "border_style": "dashed"}}}}),
        json!({"frame": {"desktop": {"surface": {"border_width_px": 1.5, "shadows": [
                {"x_px": 10, "y_px": 12, "blur_px": 0, "spread_px": 0,
                    "colour": {"light": "#27235f", "dark": "#000000"}},
                {"x_px": 0, "y_px": 30, "blur_px": 60, "spread_px": -30, "inset": false,
                    "colour": {"light": "rgba(30, 58, 42, 0.5)", "dark": "rgba(0, 0, 0, 0.6)"}}],
            "outline": {"width_px": 1.5, "style": "solid", "offset_px": -8,
                "colour": {"light": "#1e3a2a", "dark": "#cfe3d6"}}}}}}),
        json!({"frame": {"mobile": {"surround": {"background": {"light": "#000000", "dark": "#101010"}, "clip": false}},
            "widget": {"surround": {"background": "tint"}}}}),
        json!({"widget.window": {"common": {"window": {"background": {"light": "#fff", "dark": "#101828"},
            "radius": 16, "theme": "dark", "width": 480}}}}),
        json!({"widget.layout": {"widget": {"layout": "panel", "panel": {"side": "left", "width": 30,
            "width_unit": "%", "make_room": "over", "start_open": true}}},
            "widget.window": {"widget": {"window": {"width": 40, "width_unit": "%", "height": 700,
            "height_unit": "px", "resizable": false}}}}),
        json!({"widget.launcher": {"common": {"launcher": {"accent": "accent", "mode": "pill", "label": "Ask us",
            "position": "top-left", "corner_buttons": {"enabled": false}}}}}),
        json!({"widget.launcher": {"common": {"launcher": {"size_px": 64, "icon": "scissors", "icon_size_px": 30,
            "offset_x_px": 12, "hover": "lift", "entrance": "pop", "glow": false, "font": "lexend",
            "label_size_px": 14, "label_weight": 700, "label_gap_px": 10,
            "surface": {"fill": {"$none": true}, "border_width_px": 0, "shadows": []},
            "badge": {"enabled": true, "surface": {"shadows": [{"spread_px": 2, "colour": "accent"}]}},
            "bubble": {"place": "beside", "font": "nunito", "surface": {"radius_px": [16, 16, 4, 16]}},
            "corners": {"surface": {"radius_px": "pill"}},
            "art": [{"src": PICTURE, "size_pct": 150, "origin_pct": [50, 82.5], "idle": "spin", "idle_ms": 5000},
                {"src": {"light": PICTURE, "dark": "/web/chat-images/stars.svg"}, "pointer": "tilt",
                    "pointer_amount": -18, "near": {"turn_deg": 10, "open_deg": -75, "scale_pct": 120, "opacity": 1},
                    "news": "rise", "news_delay_ms": 250, "opacity": 0, "x_pct": -5, "y_pct": 5}]}}},
            "widget.window": {"common": {"window": {"open_motion": "unfold"}}}}),
        json!({"composer": {"common": {"motion": {"easing": "cubic-bezier(0.2, 0, 0, 1)", "duration_ms": 200}}}}),
        json!({"bubble.agent": {"common": {"gap_px": 10, "agent": {
            "surface": {"radius_px": [6, 16, 16, 16], "padding_px": [10, 14]},
            "tail_corner_px": 6, "tail_at": "top", "tail": true,
            "accent_line": {"width_px": 2, "colour": {"light": "#e8590c", "dark": "#ff8a3d"}, "gap_px": 14},
            "text": {"font": "nunito", "size_px": 15, "line_height": 1.42}}}}}),
        json!({"appearance": {"common": {"appearance": {"theme": {"shape": {"border_width_px": 2}},
            "misc": {"shadows": [{"x_px": 5, "y_px": 5, "colour": {"light": "#121212", "dark": "#ff3d7f"}}]}}}}}),
        json!({"frame": {"common": {"surface": {"image": {"src": PICTURE, "fit": "tile", "tile_px": 240,
                "position": "top-left", "opacity": 0.4}}},
                "mobile": {"surface": {"image": {"src": {"light": "", "dark": "/web/chat-images/stars.svg"}}}},
                "widget": {"surface": {"image": {"$none": true}}}},
            "controls": {"common": {"controls": {"send": {"surface": {"image": {"src": PICTURE, "fit": "contain"}}}}}},
            "widget.launcher": {"common": {"launcher": {"icon": "none", "image": {"src": PICTURE}}}},
            "appearance": {"common": {"appearance": {"misc": {"image": {"src": PICTURE}}}}},
            "styles": {"paper": {"image": {"src": PICTURE}}}}),
        json!({"sessions": {"common": {"views": {"first": "list", "shown": "both"}}, "widget": {"views": {"shown": "section"}}}}),
        json!({"composer": {"common": {"surface": {"fill": "hsl(210, 80%, 40%)"}}}}),
    ];
    // A single literal is refused in an overlay, so the corpus above uses pairs and tones; the
    // one entry that carries a bare hsl() literal is expected to be refused below.
    for overlay in &valid[..valid.len() - 1] {
        check(&base, overlay).unwrap_or_else(|error| panic!("{overlay}: {error}"));
        validate(&base, overlay).expect("validate agrees with check");
    }
    assert!(check(&base, valid.last().unwrap()).is_err());
}

#[test]
fn invalid_overlays_are_refused_with_a_reason() {
    let fill = |value: Value| json!({"composer": {"common": {"surface": {"fill": value}}}});
    let surface =
        |key: &str, value: Value| json!({"composer": {"common": {"surface": {key: value}}}});
    let button = |key: &str, value: Value| json!({"widget.launcher": {"common": {"launcher": {key: value}}}});
    let cases: Vec<(Value, &str)> = vec![
        // Colour grammar: only tones, hex, rgb[a]() and hsl[a]() with numbers, as a pair.
        (
            fill(json!({"light": "url(https://example.test/x.png)", "dark": "tint"})),
            "url()",
        ),
        (
            fill(json!({"light": "var(--bg-0)", "dark": "tint"})),
            "var()",
        ),
        (
            fill(json!({"light": "#fff; color: red", "dark": "tint"})),
            "';'",
        ),
        (fill(json!({"light": "#fff}", "dark": "tint"})), "brace"),
        (surface("shadows", json!([{"x_px": 1}])), "needs a colour"),
        (
            surface("shadows", json!([{"x_px": 99, "colour": "accent"}])),
            "x_px must be a number from -64 to 64",
        ),
        (
            surface("shadows", json!([{"colour": "accent", "glow": 1}])),
            "not a shadow setting",
        ),
        (
            json!({"sessions": {"common": {"views": {"first": "grid"}}}}),
            "first must be one of section, list",
        ),
        (
            json!({"sessions": {"common": {"views": {"shown": "none"}}}}),
            "shown must be one of both, section, list",
        ),
        (
            surface("outline", json!({"offset_px": -40})),
            "offset_px must be a number from -32 to 32",
        ),
        (
            surface("border_style", json!("groove")),
            "must be one of solid, dashed, dotted, double",
        ),
        (
            surface("radius_px", json!([4, 4, 4])),
            "radius_px must be a number from 0 to 64",
        ),
        (
            json!({"bubble.agent": {"common": {"agent": {"tail_at": "left"}}}}),
            "must be one of top, bottom",
        ),
        (
            json!({"bubble.agent": {"common": {"agent": {"text": {"font": "comic"}}}}}),
            "font must be one of",
        ),
        (
            json!({"bubble.agent": {"common": {"agent": {"accent_line": {"colour": "url(x)"}}}}}),
            "is not a valid colour",
        ),
        (
            surface("border_width_px", json!(17)),
            "border_width_px must be a number from 0 to 16",
        ),
        (
            fill(json!({"light": "#fff /* x */", "dark": "tint"})),
            "comment",
        ),
        (
            fill(json!({"light": "calc(1px)", "dark": "tint"})),
            "not a valid colour",
        ),
        (
            fill(json!({"light": "#12345", "dark": "tint"})),
            "not a valid colour",
        ),
        (
            fill(json!({"light": "rgb(1, 2)", "dark": "tint"})),
            "not a valid colour",
        ),
        (
            fill(json!({"light": "rgb(1, 2, 300)", "dark": "tint"})),
            "not a valid colour",
        ),
        (
            fill(json!({"light": "rgb(var(--x), 2, 3)", "dark": "tint"})),
            "var()",
        ),
        (
            fill(json!({"light": "hsl(400, 50%, 50%)", "dark": "tint"})),
            "not a valid colour",
        ),
        (
            fill(json!({"light": "rgba(1, 2, 3, 2)", "dark": "tint"})),
            "not a valid colour",
        ),
        (fill(json!({"light": "tint"})), "exactly light and dark"),
        (
            fill(json!({"light": "tint", "dark": "tint", "other": "tint"})),
            "exactly light and dark",
        ),
        (fill(json!("auto")), "not a valid colour"),
        (fill(json!(7)), "tone name"),
        (fill(json!("#2563eb")), "{light, dark} pair"),
        (fill(json!("rgb(1, 2, 3)")), "{light, dark} pair"),
        (surface("ink", json!("#ffffff")), "{light, dark} pair"),
        // Background images: links to this app's own pictures, never CSS or another site.
        (
            surface("image", json!({"src": "https://x.test/a.png"})),
            "the link of an image",
        ),
        (
            surface("image", json!({"src": format!("url({PICTURE})")})),
            "the link of an image",
        ),
        (
            surface("image", json!({"src": {"light": PICTURE}})),
            "the link of an image",
        ),
        (surface("image", json!(PICTURE)), "must be an object"),
        (
            surface("image", json!({"src": PICTURE, "fit": "zoom"})),
            "one of cover",
        ),
        (
            surface("image", json!({"src": PICTURE, "opacity": 2})),
            "0 to 1",
        ),
        (
            surface("image", json!({"src": PICTURE, "tile_px": 1})),
            "8 to 2000",
        ),
        (
            surface("image", json!({"src": PICTURE, "repeat": "x"})),
            "not an image setting",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"composer": {"image": {"src": PICTURE}}}}}}),
            "not an appearance setting",
        ),
        // Numeric ranges.
        (surface("fill_alpha", json!(1.5)), "0 to 1"),
        (surface("fill_alpha", json!(-0.1)), "0 to 1"),
        (surface("elevation", json!(5)), "0 to 4"),
        (surface("elevation", json!(1.5)), "whole number"),
        (surface("radius_px", json!(999)), "0 to 64"),
        (surface("radius_px", json!("round")), "0 to 64"),
        (surface("padding_px", json!(-1)), "0 to 64"),
        (surface("height_px", json!(5000)), "0 to 200"),
        (surface("backdrop", json!({"blur_px": 1000})), "0 to 64"),
        (
            surface("backdrop", json!({"spread": 1})),
            "not a backdrop setting",
        ),
        (surface("border", json!("dashed")), "one of line"),
        // Names.
        (surface("style", json!("no_such_style")), "Unknown style"),
        (json!({"nope": {"common": {}}}), "Unknown component"),
        (json!({"composer": {"tablet": {}}}), "layer must be"),
        (
            json!({"composer": {"common": {"rows": {}}}}),
            "cannot override",
        ),
        (
            json!({"header": {"common": {"rows": [{"left": [{"id": "x"}]}]}}}),
            "control ids",
        ),
        (
            json!({"composer": {"common": {"primary": {"left": {"align": "sideways"}}}}}),
            "must be one of top",
        ),
        (
            json!({"composer": {"common": {"compact": {"rows": {"4": {"center": ["input"]}}}}}}),
            "row 1, 2 or 3",
        ),
        (
            json!({"composer": {"common": {"primary": {"above": {"rows": {"1": {"controls": "mode"}}}}}}}),
            "list of control ids",
        ),
        (
            json!({"header": {"common": {"rows": [{"middle": []}]}}}),
            "not a row setting",
        ),
        (
            json!({"header": {"common": {"rows": [{}, {}, {}, {}]}}}),
            "more than 3 rows",
        ),
        (
            json!({"composer": {"common": {"surface": {"background": "red"}}}}),
            "not a surface setting",
        ),
        (
            json!({"composer": {"common": {"surface": {"fill": null}}}}),
            "paint nothing",
        ),
        (json!({"composer": "x"}), "object of layers"),
        // Types follow the base leaf.
        (
            json!({"composer": {"common": {"motion": {"duration_ms": "fast"}}}}),
            "must be a number",
        ),
        (
            json!({"composer": {"common": {"motion": {"easing": "url(x)"}}}}),
            "not allowed",
        ),
        (
            json!({"composer": {"common": {"motion": {"easing": "ease; x"}}}}),
            "easing",
        ),
        (
            json!({"composer": {"common": {"motion": {"made_up": 1}}}}),
            "not a setting",
        ),
        (
            json!({"controls": {"common": {"controls": {"input": {"enter_behavior": "tab"}}}}}),
            "newline, send or auto",
        ),
        (
            json!({"controls": {"common": {"controls": {"input": {"list_enter": "tab"}}}}}),
            "list or send",
        ),
        (
            json!({"controls": {"common": {"controls": {"input": {"placeholder": "x{y}"}}}}}),
            "not allowed",
        ),
        (
            json!({"controls": {"common": {"controls": {"input": {"rows": [1]}}}}}),
            "must be a number",
        ),
        (
            json!({"controls": {"common": {"controls": {"send": {"label": "Go"}}}}}),
            "not a setting",
        ),
        (
            json!({"widget.window": {"common": {"window": {"background": "#101828"}}}}),
            "{light, dark} pair",
        ),
        (
            json!({"widget.window": {"common": {"window": {"theme": "blue"}}}}),
            "light, dark",
        ),
        (
            json!({"widget.window": {"common": {"window": {"width": {"$none": true}}}}}),
            "cannot be none",
        ),
        (
            json!({"widget.window": {"widget": {"window": {"height_unit": "em"}}}}),
            "one of px, %",
        ),
        (
            json!({"widget.layout": {"widget": {"layout": "sidebar"}}}),
            "one of floating, panel",
        ),
        (
            json!({"widget.layout": {"widget": {"panel": {"side": "top"}}}}),
            "one of left, right",
        ),
        (
            json!({"widget.layout": {"widget": {"panel": {"make_room": "hide"}}}}),
            "one of push, over",
        ),
        (
            json!({"widget.layout": {"widget": {"panel": {"colour_of_page": "red"}}}}),
            "not a setting",
        ),
        (
            json!({"widget.launcher": {"common": {"launcher": {"position": "middle"}}}}),
            "one of left",
        ),
        // The widget's button.
        (button("size_px", json!(400)), "from 36 to 120"),
        (button("hover", json!("explode")), "one of grow"),
        (button("surface", json!({"elevation": 2})), "paints only"),
        (
            button("badge", json!({"surface": {"image": {"src": PICTURE}}})),
            "paints only",
        ),
        (button("art", json!([{"size_pct": 100}])), "needs a picture"),
        (
            button("art", json!([{"src": "https://example.test/x.svg"}])),
            "link of an image",
        ),
        (
            button("art", json!([{"src": PICTURE, "news": "explode"}])),
            "one of none, bounce",
        ),
        (
            button("art", json!([{"src": PICTURE, "onclick": "x"}])),
            "not a picture setting",
        ),
        (
            button("art", json!([{"src": PICTURE, "near": {"url": 1}}])),
            "not a picture setting",
        ),
        (
            button("art", json!(vec![json!({"src": PICTURE}); 13])),
            "more than 12",
        ),
        (
            json!({"widget.window": {"common": {"window": {"open_motion": "zoom"}}}}),
            "one of none, pop",
        ),
        // Agent styles.
        (json!({"styles": {"Bad Name": {}}}), "lowercase"),
        (
            json!({"styles": {"x": {"style": "glass"}}}),
            "cannot name another style",
        ),
        (
            json!({"styles": {"x": {"fill": "url(a)"}}}),
            "not a valid colour",
        ),
        (json!({"styles": {"x": 1}}), "must be an object"),
        (json!(["not an object"]), "must be an object"),
    ];
    for (overlay, fragment) in cases {
        let message = refusal(&overlay);
        assert!(
            message.contains(fragment),
            "{overlay}\n  gave: {message}\n  wanted: {fragment}"
        );
    }
}

#[test]
fn a_refusal_never_repeats_a_hostile_value_whole() {
    let hostile = format!("url(https://example.test/{})", "a".repeat(500));
    let message = refusal(&json!({"composer": {"common": {"surface": {
        "fill": {"light": hostile, "dark": "tint"}}}}}));
    assert!(message.len() < 200, "{message}");
    assert!(!message.contains("example.test"));
}

#[test]
fn the_literal_grammar_accepts_the_documented_forms_in_a_pair() {
    let base = real_base();
    for literal in [
        "#abc",
        "#aabbcc",
        "#aabbccdd",
        "rgb(1,2,3)",
        "rgb(1 2 3)",
        "rgba(1, 2, 3, 0.5)",
        "rgb(1 2 3 / 50%)",
        "rgb(10%, 20%, 30%)",
        "hsl(120, 50%, 50%)",
        "hsla(120 50% 50% / 0.2)",
        "HSL(0,0%,0%)",
    ] {
        let overlay = json!({"composer": {"common": {"surface": {
            "fill": {"light": literal, "dark": literal}}}}});
        check(&base, &overlay).unwrap_or_else(|error| panic!("{literal}: {error}"));
    }
}

#[test]
fn merge_follows_the_documented_rules() {
    // Objects merge key by key; other arrays and scalars replace; null is a value.
    let base = json!({"a": {"x": 1, "y": 2}, "list": [1, 2], "gap": 8, "fill": "tint"});
    let over = json!({"a": {"y": 3}, "list": [9], "fill": null});
    assert_eq!(
        merge(&base, &over),
        json!({"a": {"x": 1, "y": 3}, "list": [9], "gap": 8, "fill": null})
    );
    // `$none` is how a stored overlay says null.
    assert_eq!(
        merge(
            &base,
            &json!({"fill": {"$none": true}, "a": {"x": {"$none": true}}})
        ),
        json!({"a": {"x": null, "y": 2}, "list": [1, 2], "gap": 8, "fill": null})
    );
    // Keyed lists merge by id: change one, remove one, add one, keep what the app added.
    let commands = json!({"commands": [
        {"id": "new", "label": "New", "on": true},
        {"id": "undo", "label": "Undo"},
        {"id": "app_added", "label": "Added later"}]});
    let overlay = json!({"commands": [
        {"id": "new", "label": "Start"},
        {"id": "undo", "removed": true},
        {"id": "mine", "label": "Mine"}]});
    assert_eq!(
        merge(&commands, &overlay),
        json!({"commands": [
            {"id": "new", "label": "Start", "on": true},
            {"id": "app_added", "label": "Added later"},
            {"id": "mine", "label": "Mine"}]})
    );
    // A list without ids replaces, even when the overlay's items have them.
    assert_eq!(
        merge(&json!({"l": [{"x": 1}]}), &json!({"l": [{"id": "a"}]})),
        json!({"l": [{"id": "a"}]})
    );
}

#[test]
fn a_replaced_row_layout_never_hides_a_control_the_app_has() {
    let base = base_from_files(
        BTreeMap::from([(
            "f.json".to_owned(),
            json!({"components": {"bar": ["rows", "label"]},
                "common": {"label": "x", "rows": [
                    {"left": ["a"], "center": [], "right": ["b"]},
                    {"left": [], "center": ["c"], "right": []}]},
                "mobile": {}}),
        )]),
        json!({}),
    );
    let overlay =
        json!({"bar": {"common": {"rows": [{"left": ["b"], "center": [], "right": []}]}}});
    let resolved = resolve_file(&base, "f.json", "mobile", &overlay)
        .unwrap()
        .unwrap();
    // `a` and `c` were laid out by the app and the overlay lost them: appended, last row, right.
    assert_eq!(
        resolved.document["rows"],
        json!([{"left": ["b"], "center": [], "right": ["a", "c"]}])
    );
}

#[test]
fn a_header_layout_may_drop_controls() {
    let overlay =
        json!({"header": {"widget": {"rows": [{"left": [], "center": [], "right": []}]}}});
    let resolved = resolve_file(&real_base(), "chat-header.json", "widget", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(
        resolved.document["rows"],
        json!([
            {"left": [], "center": [], "right": []},
            {"left": [], "center": [], "right": ["share", "request-help", "people"]}
        ])
    );
}

#[test]
fn a_description_is_given_only_where_the_header_shows_it() {
    let line = |rows: Value, own: Value| {
        let overlay =
            json!({"header": {"widget": {"rows": rows, "controls": {"agent-details": own}}}});
        let header = resolve_file(&real_base(), "chat-header.json", "widget", &overlay)
            .unwrap()
            .unwrap()
            .document;
        described_line(&header, "\n  Answers about orders. \nInternal.")
    };
    let placed = json!([{"left": ["agent-details"], "center": [], "right": []}]);
    let shown = Some("Answers about orders.".to_owned());
    assert_eq!(line(placed.clone(), json!({"dot": true})), shown);
    assert_eq!(line(placed.clone(), json!({"description": false})), None);
    assert_eq!(line(placed.clone(), json!({"subtitle": "Hello"})), None);
    assert_eq!(line(placed, json!({"subtitle": {"$none": true}})), shown);
    let other = json!([{"left": ["agent-name"], "center": [], "right": []}]);
    assert_eq!(line(other, json!({"dot": true})), None);
}

#[test]
fn kept_header_controls_return_to_the_second_row() {
    let rows = |overlay: Value, profile: &str| {
        resolve_file(&real_base(), "chat-header.json", profile, &overlay)
            .unwrap()
            .unwrap()
            .document["rows"]
            .clone()
    };
    let common = |rows: Value| json!({"header": {"common": {"rows": rows}}});
    // One row without them: a second row is added.
    let old = common(json!([{"left": ["agent-name"], "center": [], "right": []}]));
    let returned = json!([
        {"left": ["agent-name"], "center": [], "right": []},
        {"left": [], "center": [], "right": ["share", "request-help", "people"]}
    ]);
    assert_eq!(rows(old.clone(), "desktop"), returned);
    assert_eq!(rows(old.clone(), "mobile"), returned);
    assert_eq!(rows(old, "widget"), returned);
    // Only the lost one comes back, after what the row holds; the last row is left alone.
    let moved = common(json!([
        {"left": ["share"], "center": [], "right": []},
        {"left": [], "center": [], "right": ["new-session"]},
        {"left": [], "center": ["request-help"], "right": []}
    ]));
    assert_eq!(
        rows(moved, "desktop"),
        json!([
            {"left": ["share"], "center": [], "right": []},
            {"left": [], "center": [], "right": ["new-session", "people"]},
            {"left": [], "center": ["request-help"], "right": []}
        ])
    );
    // A website layout of the agent's own.
    let widget = |rows: Value| json!({"header": {"widget": {"rows": rows}}});
    assert_eq!(
        rows(
            widget(json!([{"left": ["agent-name"], "center": [], "right": []}])),
            "widget"
        ),
        returned
    );
    // No change when all are present, wherever they are.
    let present = json!([{"left": ["people"], "center": ["share"], "right": ["request-help"]}]);
    assert_eq!(rows(common(present.clone()), "desktop"), present);
    assert_eq!(rows(widget(present.clone()), "widget"), present);
}

#[test]
fn resolution_orders_base_profile_agent_and_limits_an_agent_to_its_keys() {
    let base = fixed_base();
    let desktop = resolve_file(&base, "chat-messages.json", "desktop", &json!({}))
        .unwrap()
        .unwrap();
    let mobile = resolve_file(&base, "chat-messages.json", "mobile", &json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(desktop.document["padding_top_px"], 24);
    assert_eq!(mobile.document["padding_top_px"], 72);
    assert!(desktop.document.get("_instructions").is_none());
    assert!(desktop.document.get("components").is_none());
    // Agent common sits over base common and under the agent's own profile entry.
    let overlay = json!({"bubble.user": {
        "common": {"user": {"max_width_pct": 60}},
        "mobile": {"user": {"max_width_pct": 90}}}});
    let on_desktop = resolve_file(&base, "chat-messages.json", "desktop", &overlay)
        .unwrap()
        .unwrap();
    let on_mobile = resolve_file(&base, "chat-messages.json", "mobile", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(on_desktop.document["user"]["max_width_pct"], 60);
    assert_eq!(on_mobile.document["user"]["max_width_pct"], 90);
    // The rest of the user block, and the agent side, stay as the app has them.
    assert_eq!(
        on_desktop.document["user"]["surface"]["fill"],
        "tint_strong"
    );
    assert_eq!(on_desktop.document["agent"], desktop.document["agent"]);
    // An overlay entry for a component in another file does nothing here.
    let elsewhere =
        json!({"header": {"common": {"controls": {"more": {"surface": {"fill": "danger"}}}}}});
    assert_eq!(
        resolve_file(&base, "chat-messages.json", "desktop", &elsewhere)
            .unwrap()
            .unwrap(),
        desktop
    );
    // A stored key outside the component's list is ignored, even if a base change made it so.
    let stray = json!({"bubble.user": {"common": {"gap_px": 1, "padding_top_px": 1}}});
    assert_eq!(
        resolve_file(&base, "chat-messages.json", "desktop", &stray)
            .unwrap()
            .unwrap()
            .document,
        desktop.document
    );
    assert!(resolve_file(&base, "chat-messages.json", "tablet", &json!({})).is_err());
    assert_eq!(
        resolve_file(&base, "missing.json", "desktop", &json!({})).unwrap(),
        None
    );
}

#[test]
fn a_none_marker_resolves_to_null_and_agent_styles_travel_with_the_document() {
    let base = real_base();
    let overlay = json!({
        "styles": {"agent_glass": {"border": "line", "radius_px": 14}},
        "bubble.agent": {"common": {"agent": {"surface": {"style": "agent_glass", "fill": {"$none": true}}}}}});
    assert!(check(&base, &overlay).is_ok());
    let resolved = resolve_file(&base, "chat-messages.json", "desktop", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.document["agent"]["surface"]["fill"], Value::Null);
    assert_eq!(
        resolved.document["agent"]["surface"]["style"],
        "agent_glass"
    );
    assert_eq!(resolved.document["styles"]["agent_glass"]["radius_px"], 14);
    // Without agent styles the document carries no `styles` key at all.
    let plain = resolve_file(&base, "chat-messages.json", "desktop", &json!({}))
        .unwrap()
        .unwrap();
    assert!(plain.document.get("styles").is_none());
}

/// An agent saved before `session-shelf` became `session-button` keeps its button and its look.
#[test]
fn an_overlay_with_the_old_session_button_id_keeps_its_look() {
    let overlay = json!({"header": {"common": {
        "rows": [{"left": ["session-shelf"], "center": [], "right": []}],
        "controls": {"session-shelf": {"surface": {"fill": "tint"}}}}}});
    let resolved = resolve_file(&real_base(), "chat-header.json", "desktop", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.dropped, Vec::<String>::new());
    let look = &resolved.document["controls"]["session-shelf"];
    assert_eq!(look["surface"]["fill"], "tint");
}

#[test]
fn an_unknown_control_is_dropped_and_reported_once() {
    let base = fixed_base();
    let overlay = json!({"controls": {"common": {"controls": {
        "ghost": {"surface": {"fill": "tint"}},
        "input": {"placeholder": "Ask me"}}}}});
    let resolved = resolve_file(&base, "chat-footer.json", "desktop", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(resolved.dropped, vec!["controls.controls.ghost".to_owned()]);
    assert!(resolved.document["controls"].get("ghost").is_none());
    assert_eq!(
        resolved.document["controls"]["input"]["placeholder"],
        "Ask me"
    );
    // The base's own control settings beside it are kept.
    assert_eq!(
        resolved.document["controls"]["input"]["enter_behavior"],
        "auto"
    );
    assert_eq!(resolved.document["controls"]["input"]["list_enter"], "list");
}

#[test]
fn widget_files_resolve_with_their_defaults() {
    let base = fixed_base();
    let widget = resolve_file(&base, "chat-widget.json", "widget", &json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(widget.document["window"]["width"], 440);
    assert_eq!(widget.document["layout"], "floating");
    assert_eq!(widget.document["panel"]["width"], 400);
    assert_eq!(widget.document["launcher"]["accent"], "#4f46e5");
    assert_eq!(
        widget.document["launcher"]["corner_buttons"]["top_left"]["type"],
        "sessions"
    );
    let overlay = json!({"widget.window": {"common": {"window": {"radius": 20}}},
        "widget.launcher": {"widget": {"launcher": {"mode": "pill"}}}});
    let tuned = resolve_file(&base, "chat-widget.json", "widget", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(tuned.document["window"]["radius"], 20);
    assert_eq!(tuned.document["launcher"]["mode"], "pill");
    // Another profile sees the common layer but not the widget layer.
    let desktop = resolve_file(&base, "chat-widget.json", "desktop", &overlay)
        .unwrap()
        .unwrap();
    assert_eq!(desktop.document["launcher"]["mode"], "button");
}

#[test]
fn the_editor_view_shows_inherited_and_effective_values_and_survives_a_stale_overlay() {
    let base = fixed_base();
    let overlay = json!({"bubble.user": {"mobile": {"user": {"max_width_pct": 55}}}});
    let view = effective(&base, &overlay);
    assert_eq!(
        view["components"]["bubble.user"]["mobile"]["user"]["max_width_pct"],
        55
    );
    assert_eq!(
        view["components"]["bubble.user"]["desktop"]["user"]["max_width_pct"],
        80
    );
    assert_eq!(
        view["components"]["bubble.user"]["common"]["user"]["max_width_pct"],
        80
    );
    assert!(view["styles"]["glass"].is_object());
    let inherited = effective(&base, &json!({}));
    assert_eq!(
        inherited["components"]["bubble.user"]["mobile"]["user"]["max_width_pct"],
        80
    );
    // An overlay the current app files no longer accept is ignored, not served.
    let stale = json!({"no_longer_a_component": {"common": {}}});
    assert_eq!(effective(&base, &stale), inherited);
}

#[test]
fn contrast_is_warned_in_either_theme_and_never_refused() {
    let base = real_base();
    let low = json!({"composer": {"common": {"surface": {
        "fill": {"light": "#ffffff", "dark": "#222222"},
        "ink": {"light": "#eeeeee", "dark": "#333333"}}}}});
    let warnings = validate(&base, &low).expect("poor contrast is not refused");
    assert!(
        warnings.iter().any(|w| w.contains("light theme")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("dark theme")),
        "{warnings:?}"
    );
    let good = json!({"composer": {"common": {"surface": {
        "fill": {"light": "#ffffff", "dark": "#101010"},
        "ink": {"light": "#000000", "dark": "#ffffff"}}}}});
    assert_eq!(validate(&base, &good).unwrap(), Vec::<String>::new());
    // `auto` and an unspecified ink are judged at paint time, not here.
    let auto = json!({"composer": {"common": {"surface": {"fill": "accent", "ink": "auto"}}}});
    assert_eq!(validate(&base, &auto).unwrap(), Vec::<String>::new());
    // A see-through fill is judged over the page behind it: white ink on a nearly clear white
    // fill over the light page is unreadable.
    let clear = json!({"composer": {"common": {"surface": {
        "fill": {"light": "#ffffff", "dark": "#ffffff"}, "fill_alpha": 0.1, "ink": "theme"}}}});
    assert!(validate(&base, &clear).unwrap().is_empty());
    let washed = json!({"composer": {"common": {"surface": {
        "fill": {"light": "#ffffff", "dark": "#ffffff"}, "fill_alpha": 0.1,
        "ink": {"light": "#ffffff", "dark": "#ffffff"}}}}});
    assert!(validate(&base, &washed)
        .unwrap()
        .iter()
        .any(|w| w.contains("light theme")));
}

fn looks() -> Vec<Look> {
    looks_live().expect("looks file")
}

#[test]
fn every_look_passes_the_validator_and_warns_on_no_contrast() {
    let base = real_base();
    let looks = looks();
    assert!(!looks.is_empty(), "no looks shipped");
    for look in &looks {
        check(&base, &look.patch).unwrap_or_else(|error| panic!("{}: {error}", look.id));
        assert_eq!(
            validate(&base, &look.patch).unwrap_or_else(|error| panic!("{}: {error}", look.id)),
            Vec::<String>::new(),
            "{} warns on contrast",
            look.id
        );
        assert!(
            look_of(&looks, &look.patch) == look.id,
            "{} is not found back",
            look.id
        );
    }
}

#[test]
fn a_look_file_refuses_reserved_and_malformed_entries() {
    let empty = json!({"looks": [{"id": "glass", "label": "Frosted", "patch": {}}]});
    assert!(crate::web_config::parse_looks(empty.to_string().as_bytes()).is_err());
    let typed = json!({"looks": [{"id": "glass", "label": "Frosted",
        "patch": {"composer": {"common": {"surface": {"elevation": 2}}}}}]});
    assert_eq!(
        crate::web_config::parse_looks(typed.to_string().as_bytes())
            .expect("a plain look")
            .len(),
        1
    );
    for bad in [
        json!({"matches": []}),
        json!({"looks": [{"id": "default", "patch": {"frame": {}}}]}),
        json!({"looks": [{"id": "custom", "patch": {"frame": {}}}]}),
        json!({"looks": [{"id": "Glass", "patch": {"frame": {}}}]}),
        json!({"looks": [{"id": "a b", "patch": {"frame": {}}}]}),
        json!({"looks": [{"id": "glass", "patch": {}}]}),
        json!({"looks": [{"id": "glass", "patch": {"frame": {}}},
                         {"id": "glass", "patch": {"frame": {}}}]}),
    ] {
        assert!(
            crate::web_config::parse_looks(bad.to_string().as_bytes()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn look_of_names_the_contained_look_custom_and_default() {
    let looks = looks();
    assert_eq!(look_of(&looks, &json!({})), "default");
    // Where the website chat sits is not part of its look.
    let docked = json!({"widget.layout": {"widget": {"layout": "panel"}}});
    assert_eq!(look_of(&looks, &docked), "default");
    let glass = look(&looks, "glass").expect("glass").patch.clone();
    assert_eq!(look_of(&looks, &glass), "glass");
    // Extra agent keys the look does not name keep it recognisable.
    let mut tweaked = glass.clone();
    tweaked["frame"] = json!({"common": {"surface": {"radius_px": 6}}});
    assert_eq!(look_of(&looks, &tweaked), "glass");
    // A different value in a key the look does name is no longer that look.
    let mut changed = glass;
    changed["composer"]["common"]["surface"]["style"] = json!("look_solid");
    assert_eq!(look_of(&looks, &changed), "custom");
    assert_eq!(
        look_of(&looks, &json!({"styles": {"mine": {"elevation": 1}}})),
        "custom"
    );
    assert!(contains(
        &json!({"a": {"b": 1, "c": 2}}),
        &json!({"a": {"b": 1}})
    ));
    assert!(!contains(&json!({"a": {"b": 1}}), &json!({"a": {"c": 2}})));
}

#[test]
fn the_look_choices_and_the_shipped_presets_agree() {
    // The descriptor's enum is written by hand; the preset file is what a look really is.
    let catalog = read(config_root().join("chat-ui.settings.json"));
    let look_setting = catalog["settings"]
        .as_array()
        .expect("settings")
        .iter()
        .find(|setting| setting["id"] == "web.look")
        .cloned()
        .expect("web.look descriptor");
    let mut choices: Vec<String> = look_setting["enum"]
        .as_array()
        .expect("enum")
        .iter()
        .map(|choice| choice.as_str().expect("choice").to_owned())
        .collect();
    choices.sort();
    let mut ids: Vec<String> = looks().iter().map(|look| look.id.clone()).collect();
    ids.push("default".to_owned());
    ids.sort();
    assert_eq!(choices, ids);
}

#[test]
fn appearance_overlay_accepts_grouped_settings() {
    let overlay = json!({"appearance": {"common": {"appearance": {
        "theme": {"base": {"light": "#f4f4f5", "dark": "#1e1f22"}, "accent": "accent",
            "border_shift": 0.08, "shape": {"radius_px": 14, "elevation": 2, "blur_px": 10,
            "inner_scale": 0.6}, "font": {"family": "fraunces", "size_px": 15},
            "states": {"hover": {"shift": 0.04}, "active": {"accent_mix": 0.2}}},
        "composer": {"tone": {"shift": 0.06}, "shape": {"radius_px": null}},
        "composer_controls": {"send": {"color": "accent", "ink": "auto"}},
        "misc": {"tone": {"shift": 0.04}},
        "messages": {"user": {"color": {"light": "#dbeafe", "dark": "#1e3a5f"}}}
    }}, "mobile": {"appearance": {"misc": {"shape": {"radius_px": 20}}}}}});
    check(&real_base(), &overlay).expect("grouped appearance accepted");
    for tone in [
        json!("ink"),
        json!("derived"),
        json!({"light": "#121212", "dark": "#f2f2f2"}),
    ] {
        let overlay = json!({"appearance": {"common": {"appearance": {"misc": {"shape": {"border_tone": tone}}}}}});
        check(&real_base(), &overlay).unwrap_or_else(|error| panic!("{overlay}: {error}"));
    }
}

#[test]
fn appearance_overlay_refuses_bad_values() {
    for (overlay, expected) in [
        (
            json!({"appearance": {"common": {"appearance": {"misc": {"tone": {"shift": 0.9}}}}}}),
            "from -0.3 to 0.3",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"misc": {"color": "#ff0000"}}}}}),
            "{light, dark} pair",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"misc": {"shape": {"border_tone": "inky"}}}}}}),
            "not a valid colour",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"popover": {}}}}}),
            "not an appearance group",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"misc": {"send": {}}}}}}),
            "not an appearance setting",
        ),
        (
            json!({"appearance": {"mobile": {"appearance": {"misc": {"tone": {"shift": 0.1}}}}}}),
            "only shape",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"theme": {"font": {"family": "comic"}}}}}}),
            "must be one of",
        ),
        (
            json!({"appearance": {"common": {"appearance": {"messages": {"bot": {}}}}}}),
            "not agent or user",
        ),
    ] {
        let message = refusal(&overlay);
        assert!(message.contains(expected), "{overlay}: {message}");
    }
}

/// Every chat style template (web/pages/new-agent/templates) is one the server accepts as an
/// agent's overlay, so picking it on Identity → Profile never fails to save.
#[test]
fn every_chat_template_passes_the_check() {
    let dir = config_root().join("../../web/pages/new-agent/templates");
    let index = read(dir.join("index.json"));
    let rows = index["templates"].as_array().expect("templates list");
    assert!(rows.len() >= 13, "templates: {}", rows.len());
    let base = real_base();
    for row in rows {
        let id = row["id"].as_str().expect("id");
        let template = read(dir.join(format!("{id}.json")));
        if let Err(error) = check(&base, &template["overlay"]) {
            panic!("template {id} refused: {error}");
        }
        // A setting for a control the shipped files do not name never reaches a real chat.
        for file in ["chat-header.json", "chat-footer.json"] {
            let resolved = resolve_file(&base, file, "widget", &template["overlay"])
                .expect("resolves")
                .expect("the file exists");
            assert_eq!(resolved.dropped, Vec::<String>::new(), "{id} {file}");
        }
    }
}

#[test]
fn an_image_reaches_its_element_and_warns_once_per_part() {
    let base = real_base();
    let overlay = json!({
        "bubble.agent": {
            "common": {"agent": {"surface": {"image": {"src": PICTURE, "opacity": 0.3}}}},
            "mobile": {"agent": {"surface": {"image": {"position": "top"}}}}},
        "widget.launcher": {"common": {"launcher": {"image": {"src": PICTURE}}}}});
    let resolved = |file: &str, profile: &str| {
        resolve_file(&base, file, profile, &overlay)
            .expect("resolves")
            .expect("the file exists")
            .document
    };
    // A layout that changes one image setting keeps the others from Common.
    assert_eq!(
        resolved("chat-messages.json", "mobile")["agent"]["surface"]["image"],
        json!({"src": PICTURE, "opacity": 0.3, "position": "top"})
    );
    assert!(resolved("chat-messages.json", "mobile")["user"]["surface"]
        .get("image")
        .is_none());
    assert_eq!(
        resolved("chat-widget.json", "widget")["launcher"]["image"]["src"],
        PICTURE
    );
    let warnings = validate(&base, &overlay).expect("valid");
    let about_images = warnings
        .iter()
        .filter(|warning| warning.contains("background image"))
        .count();
    assert_eq!(about_images, 1, "{warnings:?}");
}
