use std::fs;
use std::path::{Path, PathBuf};

const SHORT_COMMIT_LEN: usize = 7;

pub fn resolve_head_short(git_entry: &Path) -> Option<String> {
    let git_dir = resolve_git_dir(git_entry)?;
    let head = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();

    if let Some(reference) = head.strip_prefix("ref: ") {
        let reference = Path::new(reference);
        if reference.is_absolute()
            || reference
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return None;
        }
        let reference_path = git_dir.join(reference);
        let commit = fs::read_to_string(&reference_path)
            .or_else(|_| {
                let common_dir = fs::read_to_string(git_dir.join("commondir"))?;
                let common_dir = Path::new(common_dir.trim());
                let common_dir = if common_dir.is_absolute() {
                    common_dir.to_path_buf()
                } else {
                    git_dir.join(common_dir)
                };
                fs::read_to_string(common_dir.join(reference))
            })
            .ok()?;
        short_commit(commit.trim())
    } else {
        short_commit(head)
    }
}

fn resolve_git_dir(git_entry: &Path) -> Option<PathBuf> {
    if git_entry.is_dir() {
        return Some(git_entry.to_path_buf());
    }

    let contents = fs::read_to_string(git_entry).ok()?;
    let gitdir = contents.trim().strip_prefix("gitdir: ")?;
    let path = Path::new(gitdir);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        git_entry.parent()?.join(path)
    };
    resolved.is_dir().then_some(resolved)
}

fn short_commit(commit: &str) -> Option<String> {
    validate_short_commit(commit).map(|value| value[..SHORT_COMMIT_LEN].to_owned())
}

pub fn validate_short_commit(commit: &str) -> Option<String> {
    if !(SHORT_COMMIT_LEN..=64).contains(&commit.len())
        || !commit.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(commit.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::resolve_head_short;
    use std::fs;
    use std::path::Path;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("build-metadata-{nonce}"));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolves_head_ref() {
        let temp = TempDir::new();
        let git_dir = temp.0.join(".git");
        fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            git_dir.join("refs/heads/main"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        assert_eq!(resolve_head_short(&git_dir).as_deref(), Some("0123456"));
    }

    #[test]
    fn resolves_detached_head() {
        let temp = TempDir::new();
        let git_dir = temp.0.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(
            git_dir.join("HEAD"),
            "abcdef0123456789abcdef0123456789abcdef01\n",
        )
        .unwrap();
        assert_eq!(resolve_head_short(&git_dir).as_deref(), Some("abcdef0"));
    }

    #[test]
    fn follows_worktree_git_file() {
        let temp = TempDir::new();
        let repo = temp.0.join("checkout");
        let git_dir = temp.0.join("worktree-data");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(repo.join(".git"), "gitdir: ../worktree-data\n").unwrap();
        fs::write(
            git_dir.join("HEAD"),
            "fedcba9876543210fedcba9876543210fedcba98\n",
        )
        .unwrap();
        assert_eq!(
            resolve_head_short(&repo.join(".git")).as_deref(),
            Some("fedcba9")
        );
    }

    #[test]
    fn follows_worktree_common_dir_for_branch_ref() {
        let temp = TempDir::new();
        let repo = temp.0.join("checkout");
        let git_dir = temp.0.join("worktree-data");
        let common_dir = temp.0.join("main-git");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&git_dir).unwrap();
        fs::create_dir_all(common_dir.join("refs/heads")).unwrap();
        fs::write(repo.join(".git"), "gitdir: ../worktree-data\n").unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git_dir.join("commondir"), "../main-git\n").unwrap();
        fs::write(
            common_dir.join("refs/heads/main"),
            "00112233445566778899aabbccddeeff00112233\n",
        )
        .unwrap();
        assert_eq!(
            resolve_head_short(&repo.join(".git")).as_deref(),
            Some("0011223")
        );
    }

    #[test]
    fn missing_ref_returns_none() {
        let temp = TempDir::new();
        let git_dir = temp.0.join(".git");
        fs::create_dir_all(&git_dir).unwrap();
        fs::write(git_dir.join("HEAD"), "ref: refs/heads/missing\n").unwrap();
        assert_eq!(resolve_head_short(Path::new(&git_dir)), None);
    }
}
