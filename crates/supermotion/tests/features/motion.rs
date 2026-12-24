use std::path::PathBuf;

use supermotion::{StillJob, render_still};

fn still(fixture: &str, props: Option<serde_json::Value>) -> Result<(), supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/motion").join(fixture);
    let mut job = StillJob::new(entry, dir.path().join("still.png"));
    job.props = props;
    render_still(&job).map(drop)
}

#[test]
fn curl_noise_cell_noise_and_fields_behave() {
    still("noise.tsx", None).expect("renders");
}
