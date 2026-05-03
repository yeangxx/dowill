//! Safe git operations bounded to a project root.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitStatusEntry {
    pub status: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitStatus {
    pub branch: String,
    pub ahead: i64,
    pub behind: i64,
    pub staged: Vec<GitStatusEntry>,
    pub unstaged: Vec<GitStatusEntry>,
    pub untracked: Vec<String>,
    pub is_repo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub diff: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitResult {
    pub success: bool,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitLogEntry {
    pub hash: String,
    pub hash_full: String,
    pub author: String,
    pub date: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitLogResult {
    pub entries: Vec<GitLogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitFile {
    pub status: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitDetail {
    pub files: Vec<GitCommitFile>,
}

#[derive(Debug, Clone)]
pub struct GitService {
    project_root: PathBuf,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum GitError {
    #[error("git command failed: {0}")]
    CommandFailed(String),
    #[error("io error: {0}")]
    Io(String),
}

pub type GitResult<T> = Result<T, GitError>;

impl GitService {
    pub fn new(project_root: impl AsRef<Path>) -> Self {
        Self {
            project_root: project_root.as_ref().to_path_buf(),
        }
    }

    fn git_cmd(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(&self.project_root);
        cmd
    }

    pub async fn status(&self) -> GitResult<GitStatus> {
        let is_repo = self.is_git_repo().await;
        if !is_repo {
            return Ok(GitStatus {
                branch: String::new(),
                ahead: 0,
                behind: 0,
                staged: Vec::new(),
                unstaged: Vec::new(),
                untracked: Vec::new(),
                is_repo: false,
            });
        }

        let branch = self.current_branch().await.unwrap_or_default();
        let (ahead, behind) = self.ahead_behind().await.unwrap_or((0, 0));

        let output = self
            .git_cmd()
            .args(["status", "--porcelain", "-u"])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        let text = String::from_utf8_lossy(&output.stdout);

        let mut staged = Vec::new();
        let mut unstaged = Vec::new();
        let mut untracked = Vec::new();

        for line in text.lines() {
            if line.len() < 3 {
                continue;
            }
            let index_status = &line[0..1];
            let worktree_status = &line[1..2];
            let path = line[3..].to_owned();

            if index_status != " " && index_status != "?" {
                staged.push(GitStatusEntry {
                    status: index_status.to_owned(),
                    path: path.clone(),
                });
            }
            if worktree_status != " " {
                unstaged.push(GitStatusEntry {
                    status: worktree_status.to_owned(),
                    path: path.clone(),
                });
            }
            if index_status == "?" {
                untracked.push(path);
            }
        }

        Ok(GitStatus {
            branch,
            ahead,
            behind,
            staged,
            unstaged,
            untracked,
            is_repo: true,
        })
    }

    pub async fn diff(&self, path: Option<&str>, staged: bool) -> GitResult<GitDiffResult> {
        let mut cmd = self.git_cmd();
        cmd.arg("diff");
        if staged {
            cmd.arg("--staged");
        }
        cmd.arg("--");
        if let Some(p) = path {
            cmd.arg(p);
        }
        let output = cmd
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        let diff = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(GitDiffResult {
            diff,
            path: path.unwrap_or("").to_owned(),
        })
    }

    pub async fn add(&self, path: &str) -> GitResult<String> {
        let output = self
            .git_cmd()
            .args(["add", "--", path])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!("git add failed: {stderr}")));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub async fn unstage(&self, path: &str) -> GitResult<String> {
        let output = self
            .git_cmd()
            .args(["reset", "HEAD", "--", path])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!(
                "git unstage failed: {stderr}"
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub async fn commit(&self, message: &str) -> GitResult<GitCommitResult> {
        let output = self
            .git_cmd()
            .args(["commit", "-m", message])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        let success = output.status.success();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let output_text = if stdout.is_empty() {
            stderr.to_string()
        } else {
            stdout.to_string()
        };
        Ok(GitCommitResult {
            success,
            output: output_text,
        })
    }

    pub async fn restore(&self, path: &str, staged: bool) -> GitResult<String> {
        let mut cmd = self.git_cmd();
        cmd.arg("restore");
        if staged {
            cmd.arg("--staged");
        }
        cmd.arg("--");
        cmd.arg(path);
        let output = cmd
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!(
                "git restore failed: {stderr}"
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub async fn log(&self, count: usize) -> GitResult<String> {
        let output = self
            .git_cmd()
            .args(["log", "--oneline", "-n", &count.to_string()])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub async fn log_entries(&self, count: usize) -> GitResult<GitLogResult> {
        let format = "%H%n%h%n%an%n%aI%n%s";
        let output = self
            .git_cmd()
            .args([
                "log",
                &format!("--pretty=format:{format}"),
                "-n",
                &count.to_string(),
            ])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            return Ok(GitLogResult {
                entries: Vec::new(),
            });
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut entries = Vec::new();
        let lines: Vec<&str> = text.lines().collect();
        let mut i = 0;
        while i + 4 < lines.len() {
            entries.push(GitLogEntry {
                hash_full: lines[i].trim().to_owned(),
                hash: lines[i + 1].trim().to_owned(),
                author: lines[i + 2].trim().to_owned(),
                date: lines[i + 3].trim().to_owned(),
                message: lines[i + 4].trim().to_owned(),
            });
            i += 5;
        }
        Ok(GitLogResult { entries })
    }

    pub async fn show_diff(&self, hash: &str) -> GitResult<GitDiffResult> {
        let output = self
            .git_cmd()
            .args(["show", "--format=", "--patch", hash])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!(
                "git show failed: {stderr}"
            )));
        }
        let diff = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(GitDiffResult {
            diff,
            path: hash.to_owned(),
        })
    }

    /// List files changed in a commit with their status (A/M/D/R etc).
    pub async fn commit_files(&self, hash: &str) -> GitResult<GitCommitDetail> {
        let output = self
            .git_cmd()
            .args(["diff-tree", "--no-commit-id", "-r", "--name-status", hash])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!(
                "git diff-tree failed: {stderr}"
            )));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut files = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.splitn(2, '\t').collect();
            if parts.len() == 2 {
                files.push(GitCommitFile {
                    status: parts[0].trim().to_owned(),
                    path: parts[1].trim().to_owned(),
                });
            }
        }
        Ok(GitCommitDetail { files })
    }

    /// Show diff for a single file in a specific commit.
    pub async fn show_file_diff(&self, hash: &str, file_path: &str) -> GitResult<GitDiffResult> {
        let output = self
            .git_cmd()
            .args(["show", "--format=", "--patch", hash, "--", file_path])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(GitError::CommandFailed(format!(
                "git show file diff failed: {stderr}"
            )));
        }
        let diff = String::from_utf8_lossy(&output.stdout).to_string();
        Ok(GitDiffResult {
            diff,
            path: file_path.to_owned(),
        })
    }

    async fn is_git_repo(&self) -> bool {
        let output = match self
            .git_cmd()
            .args(["rev-parse", "--git-dir"])
            .output()
            .await
        {
            Ok(o) => o,
            Err(_) => return false,
        };
        output.status.success()
    }

    async fn current_branch(&self) -> Option<String> {
        let output = self
            .git_cmd()
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .await
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        Some(text.trim().to_owned())
    }

    async fn ahead_behind(&self) -> GitResult<(i64, i64)> {
        let output = self
            .git_cmd()
            .args(["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])
            .output()
            .await
            .map_err(|e| GitError::Io(e.to_string()))?;
        if !output.status.success() {
            return Ok((0, 0));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let parts: Vec<&str> = text.trim().split('\t').collect();
        if parts.len() == 2 {
            let ahead = parts[0].parse().unwrap_or(0);
            let behind = parts[1].parse().unwrap_or(0);
            return Ok((ahead, behind));
        }
        Ok((0, 0))
    }
}
