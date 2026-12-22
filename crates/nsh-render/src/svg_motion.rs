use roxmltree::{Document, ParsingOptions};

pub(crate) fn is_animated(svg: &str) -> bool {
    const MARKS: [&str; 4] = ["animate", "set", "discard", "keyframes"];
    if !MARKS.iter().any(|mark| svg.contains(mark)) {
        return false;
    }
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let Ok(document) = Document::parse_with_options(svg, options) else {
        return false;
    };
    document.descendants().filter(roxmltree::Node::is_element).any(|node| match node.tag_name().name() {
        "animate" | "animateTransform" | "animateMotion" | "animateColor" | "set" | "discard" => true,
        "style" => node.descendants().filter_map(|child| child.text()).any(has_keyframes),
        _ => false,
    })
}

fn has_keyframes(css: &str) -> bool {
    css.contains("@keyframes") || css.contains("@-webkit-keyframes")
}

#[cfg(test)]
mod tests {
    use super::is_animated;

    fn svg(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">{body}</svg>"#)
    }

    #[test]
    fn every_kind_of_svg_animation_is_seen() {
        for body in [
            r#"<rect width="4" height="4"><animate attributeName="x" to="6" dur="1s"/></rect>"#,
            r#"<g><animateTransform attributeName="transform" type="rotate" to="90" dur="1s"/></g>"#,
            r#"<circle r="2"><animateMotion path="M0 0h4" dur="1s"/></circle>"#,
            r#"<rect width="4" height="4"><set attributeName="fill" to="red" begin="1s"/></rect>"#,
            "<style>@keyframes spin { to { opacity: 0 } }</style>",
            "<style><![CDATA[@-webkit-keyframes spin { to { opacity: 0 } }]]></style>",
        ] {
            assert!(is_animated(&svg(body)), "{body}");
        }
    }

    #[test]
    fn words_that_only_look_like_animation_are_not() {
        for body in [
            "<!-- <animate/> --><rect width=\"4\" height=\"4\"/>",
            r#"<rect id="animate" class="set" width="4" height="4"/>"#,
            "<text>@keyframes</text>",
            r#"<linearGradient id="a"><stop offset="0"/></linearGradient>"#,
        ] {
            assert!(!is_animated(&svg(body)), "{body}");
        }
    }
}
