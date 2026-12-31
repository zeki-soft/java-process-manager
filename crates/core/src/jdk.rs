//! PCに入っているJDKとJREを、環境変数と代表的な場所から探す。Javaは起動しない。

use std::{
    cmp::Reverse,
    collections::HashSet,
    env,
    ffi::OsString,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

use serde::Serialize;

/// 各社のインストーラーが使う、`Program Files` などの中のフォルダ。
const VENDORS: [&str; 8] = [
    "Java",
    "Eclipse Adoptium",
    "Microsoft",
    "Amazon Corretto",
    "Zulu",
    "BellSoft",
    "Semeru",
    "RedHat",
];
const MAX_RELEASE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Jdk {
    pub path: String,
    /// `release` ファイルに書かれた版。読めなければ `None`。
    pub version: Option<String>,
    /// コンパイラーがない。
    pub jre: bool,
    /// `JAVA_HOME` が指すもの。
    pub java_home: bool,
}

/// 新しい版から並べる。読めない場所は飛ばす。
pub fn installed() -> Vec<Jdk> {
    find(|name| env::var_os(name))
}

fn find(var: impl Fn(&str) -> Option<OsString>) -> Vec<Jdk> {
    let folder = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut add = |home: &Path, java_home: bool| {
        if let Some(mut jdk) = inspect(home)
            && let Ok(target) = fs::canonicalize(home)
            && seen.insert(target)
        {
            jdk.java_home = java_home;
            found.push(jdk);
        }
    };

    if let Some(home) = folder("JAVA_HOME") {
        add(&home, true);
    }
    for entry in env::split_paths(&var("PATH").unwrap_or_default()) {
        if entry
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
            && let Some(home) = entry.parent()
        {
            add(home, false);
        }
    }
    let programs = [
        folder("ProgramFiles"),
        folder("ProgramFiles(x86)"),
        folder("LOCALAPPDATA").map(|local| local.join("Programs")),
    ];
    for programs in programs.into_iter().flatten() {
        for vendor in VENDORS {
            for home in children(&programs.join(vendor)) {
                add(&home, false);
            }
        }
    }
    let user = folder("USERPROFILE");
    let in_user = |name: &str| user.as_ref().map(|user| user.join(name));
    for home in in_user(".jdks").iter().flat_map(|jdks| children(jdks)) {
        add(&home, false);
    }
    let gradle = folder("GRADLE_USER_HOME").or_else(|| in_user(".gradle"));
    for home in gradle
        .iter()
        .flat_map(|gradle| children(&gradle.join("jdks")))
    {
        // 展開したフォルダが、もう1段内側にあることもある。
        add(&home, false);
        for inner in children(&home) {
            add(&inner, false);
        }
    }
    let scoop = folder("SCOOP").or_else(|| in_user("scoop"));
    for app in scoop.iter().flat_map(|scoop| children(&scoop.join("apps"))) {
        // 版ごとのフォルダと違い、更新しても変わらない。
        add(&app.join("current"), false);
    }

    found.sort_by_cached_key(|jdk| (Reverse(version_key(jdk)), jdk.path.to_lowercase()));
    found
}

fn children(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect()
}

fn inspect(home: &Path) -> Option<Jdk> {
    let bin = home.join("bin");
    if !home.is_absolute() || !bin.join("java.exe").is_file() {
        return None;
    }
    // 末尾の区切りを除く。
    let path: PathBuf = home.components().collect();
    Some(Jdk {
        path: path.to_str()?.to_owned(),
        version: release_version(home),
        jre: !bin.join("javac.exe").is_file(),
        java_home: false,
    })
}

fn release_version(home: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    let file = File::open(home.join("release")).ok()?;
    file.take(MAX_RELEASE_BYTES).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix("JAVA_VERSION="))?;
    let version = value.trim().trim_matches('"');
    (!version.is_empty()).then(|| version.to_owned())
}

/// 数字の並びで比べる。`1.8.0_392` は8として扱う。
fn version_key(jdk: &Jdk) -> Vec<u32> {
    let version = jdk.version.as_deref().unwrap_or_default();
    let version = version.strip_prefix("1.").unwrap_or(version);
    version
        .split(|char: char| !char.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn install(home: &Path, release: Option<&str>, files: &[&str]) {
        fs::create_dir_all(home.join("bin")).unwrap();
        for file in files {
            fs::write(home.join("bin").join(file), "").unwrap();
        }
        if let Some(release) = release {
            fs::write(home.join("release"), release).unwrap();
        }
    }

    fn version(version: &str) -> String {
        format!("IMPLEMENTOR=\"x\"\r\nJAVA_VERSION=\"{version}\"\r\n")
    }

    const JDK: &[&str] = &["java.exe", "javac.exe"];

    #[test]
    fn finds_each_install_once_with_the_newest_first() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let programs = root.join("Program Files");
        let user = root.join("user");
        let jdk21 = programs.join(r"Java\jdk-21");
        install(&jdk21, Some(&version("21.0.5")), JDK);
        install(
            &programs.join(r"Eclipse Adoptium\jdk-9"),
            Some(&version("9.0.4")),
            JDK,
        );
        install(
            &programs.join(r"Java\jre8"),
            Some(&version("1.8.0_392")),
            &["java.exe"],
        );
        install(&programs.join(r"Java\broken"), Some("\u{0}?"), JDK);
        install(&programs.join(r"Zulu\empty"), Some(&version("25")), &[]);
        install(&programs.join(r"Unknown\jdk-24"), Some(&version("24")), JDK);
        install(&user.join(r".jdks\ms-21"), Some(&version("21.0.10")), JDK);
        install(
            &user.join(r".gradle\jdks\a\jdk-17"),
            Some(&version("17.0.1")),
            JDK,
        );
        install(
            &user.join(r"scoop\apps\jdk\current"),
            Some(&version("23")),
            JDK,
        );
        install(&root.join("custom"), Some(&version("22")), JDK);

        let path = env::join_paths([
            jdk21.join("bin"),
            root.join(r"custom\BIN"),
            root.join("missing").join("bin"),
            PathBuf::from("bin"),
        ]);
        let vars: HashMap<&str, OsString> = [
            ("JAVA_HOME", format!("{}\\", jdk21.display()).into()),
            ("PATH", path.unwrap()),
            ("ProgramFiles", programs.clone().into()),
            ("ProgramFiles(x86)", programs.clone().into()),
            ("LOCALAPPDATA", root.join("nowhere").into()),
            ("USERPROFILE", user.clone().into()),
        ]
        .into();
        let found = find(|name| vars.get(name).cloned());
        let summary: Vec<_> = found
            .iter()
            .map(|jdk| {
                let path = Path::new(&jdk.path).strip_prefix(root).unwrap();
                (
                    path.to_str().unwrap(),
                    jdk.version.as_deref(),
                    jdk.jre,
                    jdk.java_home,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                (r"user\scoop\apps\jdk\current", Some("23"), false, false),
                ("custom", Some("22"), false, false),
                (r"user\.jdks\ms-21", Some("21.0.10"), false, false),
                (r"Program Files\Java\jdk-21", Some("21.0.5"), false, true),
                (r"user\.gradle\jdks\a\jdk-17", Some("17.0.1"), false, false),
                (
                    r"Program Files\Eclipse Adoptium\jdk-9",
                    Some("9.0.4"),
                    false,
                    false
                ),
                (r"Program Files\Java\jre8", Some("1.8.0_392"), true, false),
                (r"Program Files\Java\broken", None, false, false),
            ]
        );
    }

    #[test]
    fn missing_or_relative_settings_are_skipped() {
        assert!(find(|_| None).is_empty());
        assert!(find(|_| Some("".into())).is_empty());
        assert!(find(|_| Some(r"relative\bin".into())).is_empty());
    }
}
