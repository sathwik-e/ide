//! GitHub pull requests and issues through the GitHub CLI (`gh`): QStar
//! never sees a token; `gh auth login` holds it.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The GitHub CLI (`QSTAR_GH` overrides it, for tests).
pub fn gh() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("QSTAR_GH").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    crate::formatter::find_tool("gh")
}

pub const INSTALL_HINT: &str = if cfg!(windows) {
    "Pull requests and issues use the GitHub CLI. Install it (winget install -e --id GitHub.cli), then run gh auth login in the terminal."
} else if cfg!(target_os = "linux") {
    "Pull requests and issues use the GitHub CLI. Install it (sudo apt install gh), then run gh auth login in the terminal."
} else {
    "Pull requests and issues use the GitHub CLI. Install it (brew install gh), then run gh auth login in the terminal."
};

/// Run `gh` in `root`; its output, or what went wrong in words.
pub fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    let gh = gh().ok_or_else(|| INSTALL_HINT.to_string())?;
    let out = crate::util::cmd(gh)
        .args(args)
        .current_dir(root)
        .env("PATH", crate::util::login_path())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("couldn't run gh: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).to_string());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if err.contains("auth login") || err.contains("not logged") {
        "GitHub CLI isn't signed in. Run gh auth login in the terminal, then try again.".into()
    } else if err.contains("no git remotes") || err.contains("not a git repository") || err.contains("none of the git remotes") {
        "This folder isn't a GitHub repository (no GitHub remote).".into()
    } else if err.is_empty() {
        format!("gh failed ({})", out.status)
    } else {
        err.lines().take(4).collect::<Vec<_>>().join(" ")
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub branch: String,
    pub draft: bool,
    /// "APPROVED", "CHANGES_REQUESTED", "REVIEW_REQUIRED" or empty.
    pub review: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub labels: Vec<String>,
}

pub const PR_FIELDS: &str = "number,title,author,headRefName,isDraft,reviewDecision";
pub const ISSUE_FIELDS: &str = "number,title,author,labels";

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn login(v: &Value) -> String {
    v.get("author").map(|a| s(a, "login")).unwrap_or_default()
}

pub fn parse_prs(json: &str) -> Vec<Pr> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|p| Pr {
                    number: p["number"].as_u64().unwrap_or(0),
                    title: s(p, "title"),
                    author: login(p),
                    branch: s(p, "headRefName"),
                    draft: p["isDraft"].as_bool().unwrap_or(false),
                    review: s(p, "reviewDecision"),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_issues(json: &str) -> Vec<Issue> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|i| Issue {
                    number: i["number"].as_u64().unwrap_or(0),
                    title: s(i, "title"),
                    author: login(i),
                    labels: i["labels"].as_array().map(|l| l.iter().map(|x| s(x, "name")).filter(|n| !n.is_empty()).collect()).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Pr {
    pub fn label(&self) -> String {
        let review = match self.review.as_str() {
            "APPROVED" => " · approved",
            "CHANGES_REQUESTED" => " · changes requested",
            _ => "",
        };
        format!("#{}  {}{}  ({} · {}{review})", self.number, self.title, if self.draft { " [draft]" } else { "" }, self.author, self.branch)
    }
}

impl Issue {
    pub fn label(&self) -> String {
        let labels = if self.labels.is_empty() { String::new() } else { format!(" · {}", self.labels.join(", ")) };
        format!("#{}  {}  ({}{labels})", self.number, self.title, self.author)
    }
}

pub const VIEW_FIELDS: &str = "number,title,author,body,state,url,comments";

/// A pull request's or issue's conversation, as Markdown.
pub fn conversation(json: &str, kind: &str) -> String {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out = format!(
        "# {} #{}: {}\n\n{} · opened by @{} · {}\n\n",
        kind,
        v["number"].as_u64().unwrap_or(0),
        s(&v, "title"),
        s(&v, "state").to_lowercase(),
        login(&v),
        s(&v, "url")
    );
    let body = s(&v, "body");
    out.push_str(if body.trim().is_empty() { "_No description._" } else { body.trim() });
    out.push('\n');
    for c in v["comments"].as_array().cloned().unwrap_or_default() {
        out.push_str(&format!("\n---\n\n**@{}** · {}\n\n{}\n", login(&c), s(&c, "createdAt").get(..10).unwrap_or(""), s(&c, "body").trim()));
    }
    out
}

/// The URL `gh … create` printed (its last line that is one).
pub fn created_url(stdout: &str) -> Option<String> {
    stdout.lines().rev().map(str::trim).find(|l| l.starts_with("https://")).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn reads_pull_requests_and_issues() {
        let prs = parse_prs(r#"[{"number":7,"title":"Fix crash","author":{"login":"ana"},"headRefName":"fix","isDraft":true,"reviewDecision":"APPROVED"}]"#);
        assert_eq!(prs.len(), 1);
        assert_eq!(prs[0].label(), "#7  Fix crash [draft]  (ana · fix · approved)");
        let issues = parse_issues(r#"[{"number":3,"title":"Slow start","author":{"login":"bo"},"labels":[{"name":"bug"},{"name":"perf"}]}]"#);
        assert_eq!(issues[0].label(), "#3  Slow start  (bo · bug, perf)");
        assert!(parse_prs("not json").is_empty());
    }

    #[core::prelude::v1::test]
    fn conversation_as_markdown() {
        let md = conversation(
            r#"{"number":3,"title":"Slow start","author":{"login":"bo"},"body":"It takes 9 s.","state":"OPEN","url":"https://github.com/o/r/issues/3","comments":[{"author":{"login":"ana"},"body":"Same here","createdAt":"2026-12-01T10:00:00Z"}]}"#,
            "Issue",
        );
        assert!(md.starts_with("# Issue #3: Slow start\n\nopen · opened by @bo · https://github.com/o/r/issues/3"));
        assert!(md.contains("It takes 9 s."));
        assert!(md.contains("**@ana** · 2026-12-01\n\nSame here"));
        assert_eq!(created_url("Creating pull request…\nhttps://github.com/o/r/pull/9\n").as_deref(), Some("https://github.com/o/r/pull/9"));
    }
}
