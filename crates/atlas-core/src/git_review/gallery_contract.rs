//! What the UI gallery reads of a `git_diff` reply.

use serde_json::{Value, json};

use super::{merge_by_path, parse};

/// Contract with the UI gallery (`apps/desktop/gallery`): `__fixtures__/git-diff.json` is the REAL
/// serialization of a `git_diff` reply (parse, then `merge_by_path`): a changed file, a new one, a rename and a
/// file that became a symlink. `UPDATE_FIXTURES=1` regenerates it.
#[test]
fn git_diff_fixture_is_the_real_serialization() {
    let diff = concat!(
        "diff --git a/src/app.ts b/src/app.ts\n",
        "index 3f1c2a1..9b0d4e7 100644\n",
        "--- a/src/app.ts\n",
        "+++ b/src/app.ts\n",
        "@@ -1,3 +1,3 @@\n",
        " import { serve } from \"./server\";\n",
        "-serve(3000);\n",
        "+serve(Number(process.env.PORT ?? 3000));\n",
        " export {};\n",
        "diff --git a/docs/setup.md b/docs/setup.md\n",
        "new file mode 100644\n",
        "index 0000000..1c5a9f2\n",
        "--- /dev/null\n",
        "+++ b/docs/setup.md\n",
        "@@ -0,0 +1,2 @@\n",
        "+# Setup\n",
        "+Run `bun install`.\n",
        "diff --git a/src/util.ts b/src/lib/util.ts\n",
        "similarity index 100%\n",
        "rename from src/util.ts\n",
        "rename to src/lib/util.ts\n",
        "diff --git a/config.json b/config.json\n",
        "deleted file mode 100644\n",
        "index 7a1b2c3..0000000\n",
        "--- a/config.json\n",
        "+++ /dev/null\n",
        "@@ -1 +0,0 @@\n",
        "-{}\n",
        "diff --git a/config.json b/config.json\n",
        "new file mode 120000\n",
        "index 0000000..4d5e6f7\n",
        "--- /dev/null\n",
        "+++ b/config.json\n",
        "@@ -0,0 +1 @@\n",
        "+config.shared.json\n",
    );
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/lib/__fixtures__/git-diff.json");
    let value = json!({"base": "main", "files": merge_by_path(parse(diff, false))});
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(
        &mut buf,
        serde_json::ser::PrettyFormatter::with_indent(b"\t"),
    );
    serde::Serialize::serialize(&value, &mut ser).unwrap();
    let fresh = String::from_utf8(buf).unwrap() + "\n";
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &fresh).unwrap();
    }
    let committed = std::fs::read_to_string(&path)
        .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it");
    let committed: Value = serde_json::from_str(&committed).unwrap();
    let fresh: Value = serde_json::from_str(&fresh).unwrap();
    assert_eq!(
        committed, fresh,
        "stale fixture: re-run with UPDATE_FIXTURES=1"
    );
}
