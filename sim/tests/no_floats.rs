//! The library has no float: two machines must get the same ground.
// It reads its own sources, which are in no project.
#![allow(clippy::disallowed_methods)]

#[test]
fn no_floats() {
    for file in std::fs::read_dir("src").unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            assert!(
                !code.contains("f32") && !code.contains("f64"),
                "{}:{}",
                path.display(),
                n + 1
            );
        }
    }
}
