use std::path::{Path, PathBuf};

use crate::Error;

pub(crate) const GUIDE: &str = include_str!("../../../skills/supermotion/SKILL.md");

const REFERENCE: &[(&str, &str)] = &[
    ("design", include_str!("../../../skills/supermotion/reference/design.md")),
    ("three", include_str!("../../../skills/supermotion/reference/three.md")),
    ("physics", include_str!("../../../skills/supermotion/reference/physics.md")),
    ("api", include_str!("../../../skills/supermotion/reference/api.md")),
    ("blocks", include_str!("../../../skills/supermotion/reference/blocks.md")),
    ("charts-geo", include_str!("../../../skills/supermotion/reference/charts-geo.md")),
    ("media-fx", include_str!("../../../skills/supermotion/reference/media-fx.md")),
    ("audio-captions", include_str!("../../../skills/supermotion/reference/audio-captions.md")),
    ("review", include_str!("../../../skills/supermotion/reference/review.md")),
    ("porting", include_str!("../../../skills/supermotion/reference/porting.md")),
];

const ALIASES: &[(&str, &str)] = &[
    ("story", "design"),
    ("styles", "design"),
    ("spec", "design"),
    ("craft-motion", "design"),
    ("storyboard", "design"),
    ("genre-launch", "design"),
    ("genre-explainer", "design"),
    ("genre-data", "design"),
    ("genre-vertical", "design"),
    ("genre-three", "design"),
    ("animation", "api"),
    ("timeline", "api"),
    ("timing", "api"),
    ("transitions", "api"),
    ("morph", "api"),
    ("data", "api"),
    ("code", "blocks"),
    ("text", "blocks"),
    ("tex", "blocks"),
    ("charts", "charts-geo"),
    ("geo", "charts-geo"),
    ("video", "media-fx"),
    ("effects", "media-fx"),
    ("shapes", "media-fx"),
    ("lottie", "media-fx"),
    ("audio", "audio-captions"),
    ("voice", "audio-captions"),
    ("captions", "audio-captions"),
    ("output", "review"),
    ("studio", "review"),
    ("fonts", "review"),
    ("templates", "review"),
];

pub(crate) fn reference(area: &str) -> Result<&'static str, Error> {
    let canonical = ALIASES.iter().find(|(alias, _)| *alias == area).map_or(area, |(_, target)| *target);
    REFERENCE.iter().find(|(name, _)| *name == canonical).map(|(_, page)| *page).ok_or_else(|| {
        let known: Vec<&str> = REFERENCE.iter().map(|(name, _)| *name).collect();
        Error::invalid(format!("no reference page {area:?} (pages: {})", known.join(", ")))
    })
}

pub(crate) fn naming(name: &str) -> Option<&'static str> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let mentions = |page: &str| {
        page.match_indices(name)
            .filter(|(at, _)| !page[..*at].ends_with(part) && !page[at + name.len()..].starts_with(part))
            .count()
    };
    let counted = REFERENCE.iter().map(|(area, page)| (mentions(page), *area));
    counted.filter(|(count, _)| *count > 0).max_by_key(|(count, _)| *count).map(|(_, area)| area)
}

pub(crate) fn write(path: &Path, force: bool) -> Result<Vec<PathBuf>, Error> {
    let pages = path.parent().unwrap_or(Path::new("")).join("reference");
    let mut files = vec![(path.to_path_buf(), GUIDE)];
    files.extend(REFERENCE.iter().map(|(name, page)| (pages.join(format!("{name}.md")), *page)));
    if !force {
        let existing: Vec<String> =
            files.iter().filter(|(path, _)| path.exists()).map(|(path, _)| path.display().to_string()).collect();
        if !existing.is_empty() {
            return Err(Error::invalid(format!("refusing to overwrite {} (pass --force)", existing.join(", "))));
        }
    }
    std::fs::create_dir_all(&pages).map_err(|error| Error::io(format!("creating {}", pages.display()), error))?;
    for (path, text) in &files {
        std::fs::write(path, text).map_err(|error| Error::io(format!("writing {}", path.display()), error))?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}
