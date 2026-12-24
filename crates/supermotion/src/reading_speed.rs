use serde_json::Value;

use crate::review::{Finding, Severity, node_name};

pub const DEFAULT_MAX_CPS: f64 = 20.0;
const TOO_FAST: &str = "MOTION_W019";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CaptionPage {
    text: String,
    start_ms: f64,
    end_ms: f64,
}

pub(crate) fn parse_pages(data: &Value) -> Vec<CaptionPage> {
    let pages = data.as_array().map(Vec::as_slice).unwrap_or_default();
    pages
        .iter()
        .filter_map(|page| {
            Some(CaptionPage {
                text: page.get("text")?.as_str()?.to_owned(),
                start_ms: page.get("startMs")?.as_f64()?,
                end_ms: page.get("endMs")?.as_f64()?,
            })
        })
        .collect()
}

pub(crate) fn findings(pages: &[CaptionPage], max_cps: f64) -> Vec<Finding> {
    pages
        .iter()
        .filter_map(|page| {
            let shown = page.end_ms - page.start_ms;
            let cps = page.text.chars().count() as f64 * 1000.0 / shown;
            (shown > 0.0 && cps > max_cps).then(|| {
                let message = format!(
                    "caption {:?} needs {} characters a second; show fewer words (maxWords) or slow the narration",
                    node_name(&page.text),
                    cps.ceil()
                );
                Finding::new(TOO_FAST, Severity::Warning, None, message)
                    .with_fix(format!("keep each page at {max_cps} characters a second or fewer"))
            })
        })
        .collect()
}
