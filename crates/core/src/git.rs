//! Gitリポジトリ・ワークツリー・ブランチの検出。`git.exe` に頼らず `.git` を直接読む。

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// アプリ設定（`apps.json`）に任意で関連付けるGit情報。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitConfig {
    /// リポジトリ名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// 関連付けるワークツリーのルートパス。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<PathBuf>,
    /// 関連付けるブランチ名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl GitConfig {
    /// 空白だけの値を `None` に整え、すべて空なら `None` を返す。
    pub fn normalized(self) -> Option<Self> {
        let trim = |value: Option<String>| {
            value.and_then(|v| {
                let trimmed = v.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            })
        };
        let worktree_path = self.worktree_path.and_then(|path| {
            let text = path.to_string_lossy();
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
        });
        let config = Self {
            repository: trim(self.repository),
            worktree_path,
            branch: trim(self.branch),
        };
        if config.repository.is_none() && config.worktree_path.is_none() && config.branch.is_none()
        {
            None
        } else {
            Some(config)
        }
    }
}

/// 検出・解決されたGitワークツリー情報。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInfo {
    /// リポジトリ名（メインリポジトリのフォルダ名など）。
    pub repository: String,
    /// メインリポジトリのルートパス。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_path: Option<String>,
    /// このワークツリーのルートパス。
    pub worktree_path: String,
    /// 現在のブランチ名。detached HEAD 等では `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// detached HEAD の場合の短縮コミットハッシュ。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// リンクドワークツリーかどうか。
    #[serde(default)]
    pub linked_worktree: bool,
    /// ワークツリーまたは作業フォルダが削除されているか。
    #[serde(default)]
    pub missing: bool,
}

impl GitInfo {
    /// 人向けの短い表示（例: `my-repo @ feature/a`）。
    pub fn label(&self) -> String {
        let head = self
            .branch
            .as_deref()
            .or(self.commit.as_deref())
            .unwrap_or("HEAD");
        format!("{} @ {head}", self.repository)
    }
}

/// 設定画面などで指定パスから調べたGit情報と、同じリポジトリのワークツリー一覧。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInspection {
    pub current: Option<GitInfo>,
    pub worktrees: Vec<GitInfo>,
}

/// 指定パスのGitワークツリー情報を検出する。Git管理外や存在しないパスでは `None`。
pub fn detect(path: &Path) -> Option<GitInfo> {
    let resolved = locate(path)?;
    Some(resolved.info)
}

/// 指定パスのGit情報と、同じリポジトリに属するワークツリー一覧を返す。
pub fn inspect(path: &Path) -> GitInspection {
    let Some(resolved) = locate(path) else {
        return GitInspection::default();
    };
    let mut worktrees = Vec::new();
    let mut seen = Vec::new();
    let mut push_unique = |info: GitInfo| {
        if !seen
            .iter()
            .any(|existing: &String| same_path(existing, &info.worktree_path))
        {
            seen.push(info.worktree_path.clone());
            worktrees.push(info);
        }
    };

    // メインワークツリー
    if let Some(main_root) = main_worktree_root(&resolved.common_dir)
        && let Some(main_info) = detect(&main_root)
    {
        push_unique(main_info);
    }

    // リンクドワークツリー（.git/worktrees/*/gitdir）
    if let Ok(entries) = fs::read_dir(resolved.common_dir.join("worktrees")) {
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Ok(raw) = fs::read_to_string(dir.join("gitdir")) else {
                continue;
            };
            let target = raw.trim();
            if target.is_empty() {
                continue;
            }
            let git_file = resolve_relative(&dir, target);
            let Some(worktree_root) = git_file.parent() else {
                continue;
            };
            if let Some(info) = detect(worktree_root) {
                push_unique(info);
            }
        }
    }

    push_unique(resolved.info.clone());
    GitInspection {
        current: Some(resolved.info),
        worktrees,
    }
}

/// 作業フォルダと任意の `GitConfig` から、表示・記録に使う `GitInfo` を組み立てる。
pub fn resolve(working_directory: &Path, configured: Option<&GitConfig>) -> Option<GitInfo> {
    let probe = configured
        .and_then(|git| git.worktree_path.as_deref())
        .unwrap_or(working_directory);
    if let Some(mut detected) = detect(probe) {
        let matches_configured = configured
            .and_then(|git| git.worktree_path.as_deref())
            .is_none_or(|expected| same_path(&detected.worktree_path, &display_path(expected)));
        if matches_configured {
            if let Some(git) = configured
                && let Some(repo) = git.repository.as_deref().filter(|s| !s.trim().is_empty())
            {
                detected.repository = repo.trim().to_owned();
            }
            return Some(detected);
        }
    }
    // ワークツリーまたは作業フォルダが消えていても、設定にGit情報があれば missing として返す。
    let git = configured?;
    let worktree_path = git.worktree_path.as_deref().unwrap_or(working_directory);
    let repository = git
        .repository
        .clone()
        .or_else(|| folder_name(worktree_path))
        .unwrap_or_else(|| "unknown".to_owned());
    Some(GitInfo {
        repository,
        repository_path: None,
        worktree_path: display_path(worktree_path),
        branch: git.branch.clone(),
        commit: None,
        linked_worktree: false,
        missing: !worktree_path.exists() || detect(worktree_path).is_none(),
    })
}

/// 起動時に記録した `GitInfo` の現在の状態を再確認する。
/// ワークツリーが削除されていれば `missing: true` を立てた情報を返す。
pub fn refresh_recorded(recorded: &GitInfo, working_directory: Option<&Path>) -> GitInfo {
    let worktree = Path::new(&recorded.worktree_path);
    let workdir_ok = working_directory.is_none_or(Path::exists);
    if !worktree.exists() || !workdir_ok {
        return GitInfo {
            missing: true,
            ..recorded.clone()
        };
    }
    match detect(worktree) {
        Some(mut live) if same_path(&live.worktree_path, &recorded.worktree_path) => {
            if !recorded.repository.is_empty() {
                live.repository = recorded.repository.clone();
            }
            live.missing = false;
            live
        }
        _ => GitInfo {
            missing: true,
            ..recorded.clone()
        },
    }
}

/// Windowsでのパス比較（大文字・小文字、末尾の区切り、8.3短縮パスを吸収する）。
pub fn same_path(left: &str, right: &str) -> bool {
    if normalize_for_compare(left) == normalize_for_compare(right) {
        return true;
    }
    let left_canon = normalize_existing(Path::new(left));
    let right_canon = normalize_existing(Path::new(right));
    normalize_for_compare(&display_path(&left_canon))
        == normalize_for_compare(&display_path(&right_canon))
}

fn normalize_for_compare(path: &str) -> String {
    let trimmed = path.trim().replace('/', "\\");
    let stripped = trimmed
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| trimmed.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or(trimmed);
    let stripped = match stripped.strip_suffix('\\') {
        Some(rest) if !rest.ends_with(':') => rest.to_owned(),
        _ => stripped,
    };
    stripped.to_lowercase()
}

struct Located {
    info: GitInfo,
    common_dir: PathBuf,
}

fn locate(path: &Path) -> Option<Located> {
    locate_until(path, None)
}

fn locate_until(path: &Path, stop_at: Option<&Path>) -> Option<Located> {
    if !path.exists() {
        return None;
    }
    let start = if path.is_file() { path.parent()? } else { path };
    let stop_at = stop_at.map(normalize_existing);
    let mut current = normalize_existing(start);
    loop {
        let dot_git = current.join(".git");
        if dot_git.exists() {
            return parse_worktree(&current, &dot_git);
        }
        if stop_at
            .as_deref()
            .is_some_and(|limit| same_path(&display_path(&current), &display_path(limit)))
        {
            return None;
        }
        if !current.pop() {
            return None;
        }
    }
}

fn parse_worktree(worktree_root: &Path, dot_git: &Path) -> Option<Located> {
    let (git_dir, common_dir, linked_worktree) = if dot_git.is_dir() {
        let dir = normalize_existing(dot_git);
        (dir.clone(), dir, false)
    } else if dot_git.is_file() {
        let content = fs::read_to_string(dot_git).ok()?;
        let line = content.lines().next()?.trim();
        let raw_target = line.strip_prefix("gitdir:")?.trim();
        if raw_target.is_empty() {
            return None;
        }
        let git_dir = resolve_relative(worktree_root, raw_target);
        if !git_dir.is_dir() {
            return None;
        }
        let git_dir = normalize_existing(&git_dir);
        let common_dir = match fs::read_to_string(git_dir.join("commondir")) {
            Ok(raw) if !raw.trim().is_empty() => {
                let candidate = resolve_relative(&git_dir, raw.trim());
                if candidate.is_dir() {
                    normalize_existing(&candidate)
                } else {
                    git_dir.clone()
                }
            }
            _ => git_dir.clone(),
        };
        let linked = !same_path(&display_path(&git_dir), &display_path(&common_dir));
        (git_dir, common_dir, linked)
    } else {
        return None;
    };

    let (branch, commit) = read_head(&git_dir.join("HEAD"));
    let repo_root = main_worktree_root(&common_dir).unwrap_or_else(|| common_dir.clone());
    let repository = folder_name(&repo_root)
        .map(|name| name.strip_suffix(".git").unwrap_or(&name).to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| display_path(&repo_root));

    Some(Located {
        info: GitInfo {
            repository,
            repository_path: Some(display_path(&repo_root)),
            worktree_path: display_path(worktree_root),
            branch,
            commit,
            linked_worktree,
            missing: false,
        },
        common_dir,
    })
}

fn main_worktree_root(common_dir: &Path) -> Option<PathBuf> {
    let is_dot_git = common_dir
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(".git"));
    if is_dot_git {
        common_dir.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

fn read_head(head_file: &Path) -> (Option<String>, Option<String>) {
    let Ok(content) = fs::read_to_string(head_file) else {
        return (None, None);
    };
    let line = content.lines().next().unwrap_or("").trim();
    if let Some(reference) = line.strip_prefix("ref:") {
        let reference = reference.trim();
        let branch = reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_owned();
        return ((!branch.is_empty()).then_some(branch), None);
    }
    if line.len() >= 7 && line.chars().all(|c| c.is_ascii_hexdigit()) {
        return (None, Some(line[..7].to_owned()));
    }
    (None, None)
}

fn resolve_relative(base: &Path, target: &str) -> PathBuf {
    let candidate = PathBuf::from(target);
    let joined = if candidate.is_absolute() {
        candidate
    } else {
        base.join(candidate)
    };
    clean_path(&joined)
}

fn normalize_existing(path: &Path) -> PathBuf {
    match fs::canonicalize(path) {
        Ok(canonical) => strip_verbatim_prefix(&canonical),
        Err(_) => clean_path(path),
    }
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn clean_path(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    output
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = match text.strip_suffix('\\') {
        Some(rest) if !rest.ends_with(':') => rest,
        _ => &text,
    };
    trimmed.to_owned()
}

fn folder_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn detects_main_and_linked_worktrees_and_missing_state() {
        let root = tempdir().unwrap();
        let repo = root.path().join("demo-service");
        let dot_git = repo.join(".git");
        let wt_meta = dot_git.join("worktrees").join("feature-x");
        let linked = root.path().join("demo-feature-x");
        let sub = linked.join("module-a");

        fs::create_dir_all(&wt_meta).unwrap();
        fs::create_dir_all(&sub).unwrap();
        fs::write(dot_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(wt_meta.join("HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        fs::write(wt_meta.join("commondir"), "../..\n").unwrap();
        fs::write(
            wt_meta.join("gitdir"),
            format!("{}\n", linked.join(".git").display()),
        )
        .unwrap();
        fs::write(
            linked.join(".git"),
            format!("gitdir: {}\n", wt_meta.display()),
        )
        .unwrap();

        let main_info = detect(&repo).unwrap();
        assert_eq!(main_info.repository, "demo-service");
        assert_eq!(main_info.branch.as_deref(), Some("main"));
        assert!(!main_info.linked_worktree);
        assert!(!main_info.missing);

        let linked_info = detect(&sub).unwrap();
        assert_eq!(linked_info.repository, "demo-service");
        assert_eq!(linked_info.branch.as_deref(), Some("feature/x"));
        assert!(linked_info.linked_worktree);
        assert!(same_path(
            &linked_info.worktree_path,
            &display_path(&linked)
        ));

        let inspected = inspect(&sub);
        assert_eq!(inspected.worktrees.len(), 2);

        // ワークツリーを削除すると missing になる。
        fs::remove_dir_all(&linked).unwrap();
        let refreshed = refresh_recorded(&linked_info, Some(&sub));
        assert!(refreshed.missing);
    }

    #[test]
    fn detects_detached_head_and_non_git_folder() {
        let root = tempdir().unwrap();
        let plain = root.path().join("plain-app");
        fs::create_dir_all(&plain).unwrap();
        assert!(locate_until(&plain, Some(root.path())).is_none());
        assert!(detect(&root.path().join("does-not-exist")).is_none());

        let detached = root.path().join("detached-repo");
        fs::create_dir_all(detached.join(".git")).unwrap();
        fs::write(
            detached.join(".git").join("HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        let info = detect(&detached).unwrap();
        assert_eq!(info.branch, None);
        assert_eq!(info.commit.as_deref(), Some("0123456"));
    }
}
