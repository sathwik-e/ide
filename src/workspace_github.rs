//! GitHub: pull requests and issues for the open folder's repository,
//! through the GitHub CLI.

use std::path::PathBuf;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::*;

use super::{Workspace, prompt_glue::Answer};
use crate::{github, palette::Prompt};

actions!(github_cmd, [PullRequests, Issues, CreatePullRequest, CreateIssue, OpenRepository]);

pub fn commands() -> Vec<(&'static str, Option<&'static str>, Box<dyn Action>)> {
    vec![
        ("GitHub: Pull Requests…", None, Box::new(PullRequests)),
        ("GitHub: Issues…", None, Box::new(Issues)),
        ("GitHub: Create Pull Request…", None, Box::new(CreatePullRequest)),
        ("GitHub: Create Issue…", None, Box::new(CreateIssue)),
        ("GitHub: Open Repository in Browser", None, Box::new(OpenRepository)),
    ]
}

struct GitHubNotice;

impl Workspace {
    pub(super) fn github_actions(&self, root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &PullRequests, window, cx| this.gh_pull_requests(window, cx)))
            .on_action(cx.listener(|this, _: &Issues, window, cx| this.gh_issues(window, cx)))
            .on_action(cx.listener(|this, _: &CreatePullRequest, window, cx| this.gh_create_pr(window, cx)))
            .on_action(cx.listener(|this, _: &CreateIssue, window, cx| this.gh_create_issue(window, cx)))
            .on_action(cx.listener(|this, _: &OpenRepository, window, cx| {
                this.gh_then(vec!["browse".into()], "Opening the repository…", |_, _, _, _| {}, window, cx);
            }))
    }

    fn gh_note(&self, message: impl Into<SharedString>, error: bool, window: &mut Window, cx: &mut App) {
        let n = if error { Notification::error(message.into()) } else { Notification::info(message.into()) };
        window.push_notification(n.title("GitHub").id::<GitHubNotice>(), cx);
    }

    /// The open folder, if it's a git repository.
    fn gh_root(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<PathBuf> {
        match self.root(cx) {
            Some(r) if crate::git::is_repo(&r) => Some(r),
            Some(_) => {
                self.gh_note("This folder isn't a git repository.", true, window, cx);
                None
            }
            None => {
                self.gh_note("Open a repository folder first.", true, window, cx);
                None
            }
        }
    }

    /// Run `gh` off the main thread, then `then` with its output.
    fn gh_then(
        &mut self,
        args: Vec<String>,
        busy: &str,
        then: impl FnOnce(&mut Workspace, String, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.gh_root(window, cx) else { return };
        if github::gh().is_none() {
            return self.gh_note(github::INSTALL_HINT, true, window, cx);
        }
        self.gh.busy = Some(busy.to_string());
        cx.notify();
        let task = cx.background_spawn(async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            github::run(&root, &args)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.gh.busy = None;
                cx.notify();
                match result {
                    Ok(out) => then(w, out, window, cx),
                    Err(e) => w.gh_note(e, true, window, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn gh_pull_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let args = vec!["pr".into(), "list".into(), "--limit".into(), "100".into(), "--json".into(), github::PR_FIELDS.into()];
        self.gh_then(
            args,
            "Loading pull requests…",
            |w, out, window, cx| {
                let prs = github::parse_prs(&out);
                if prs.is_empty() {
                    return w.gh_note("No open pull requests.", false, window, cx);
                }
                let items = prs.iter().map(|p| (p.label(), p.number.to_string())).collect();
                let prompt = Prompt {
                    placeholder: format!("{} open pull requests: pick one", prs.len()),
                    empty_hint: "No pull request matches".into(),
                    icon: Some(Lucide::GitPullRequest),
                    ..Default::default()
                };
                w.ask_with(
                    prompt,
                    items,
                    move |w, answer, window, cx| {
                        let Answer::Picked(n) = answer else { return };
                        w.gh_pr_actions(n, window, cx);
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn gh_pr_actions(&mut self, number: String, window: &mut Window, cx: &mut Context<Self>) {
        let items = vec![
            ("Show Changes".to_string(), "diff".to_string()),
            ("Show Conversation".to_string(), "view".to_string()),
            ("Check Out Branch".to_string(), "checkout".to_string()),
            ("Open on GitHub".to_string(), "web".to_string()),
        ];
        let prompt = Prompt { placeholder: format!("Pull request #{number}"), icon: Some(Lucide::GitPullRequest), ..Default::default() };
        self.ask_with(
            prompt,
            items,
            move |w, answer, window, cx| {
                let Answer::Picked(what) = answer else { return };
                match what.as_str() {
                    "diff" => w.gh_then(
                        vec!["pr".into(), "diff".into(), number.clone(), "--color".into(), "never".into()],
                        "Loading the changes…",
                        move |w, patch, window, cx| {
                            if !w.open_patch(format!("PR #{number}"), &patch, None, window, cx) {
                                w.gh_note(format!("Pull request #{number} changes no file contents."), false, window, cx);
                            }
                        },
                        window,
                        cx,
                    ),
                    "view" => w.gh_show(true, number.clone(), window, cx),
                    "checkout" => w.gh_then(
                        vec!["pr".into(), "checkout".into(), number.clone()],
                        "Checking out…",
                        move |w, _, window, cx| {
                            w.git.update(cx, |g, cx| g.refresh(cx));
                            w.gh_note(format!("Checked out pull request #{number}."), false, window, cx);
                        },
                        window,
                        cx,
                    ),
                    _ => w.gh_then(vec!["pr".into(), "view".into(), number.clone(), "--web".into()], "Opening…", |_, _, _, _| {}, window, cx),
                }
            },
            window,
            cx,
        );
    }

    /// A pull request's or issue's conversation in a Markdown tab.
    fn gh_show(&mut self, pr: bool, number: String, window: &mut Window, cx: &mut Context<Self>) {
        let kind = if pr { "pr" } else { "issue" };
        let args = vec![kind.into(), "view".into(), number.clone(), "--json".into(), github::VIEW_FIELDS.into()];
        self.gh_then(
            args,
            "Loading…",
            move |w, json, window, cx| {
                let md = github::conversation(&json, if pr { "Pull request" } else { "Issue" });
                let dir = std::env::temp_dir().join(format!("qstar-github-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&dir);
                let file = dir.join(format!("{}-{number}.md", if pr { "pr" } else { "issue" }));
                match std::fs::write(&file, md) {
                    Ok(()) => w.open_path(file, window, cx),
                    Err(e) => w.gh_note(format!("Couldn't show it: {e}"), true, window, cx),
                }
            },
            window,
            cx,
        );
    }

    pub(super) fn gh_issues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let args = vec!["issue".into(), "list".into(), "--limit".into(), "100".into(), "--json".into(), github::ISSUE_FIELDS.into()];
        self.gh_then(
            args,
            "Loading issues…",
            |w, out, window, cx| {
                let issues = github::parse_issues(&out);
                if issues.is_empty() {
                    return w.gh_note("No open issues.", false, window, cx);
                }
                let items = issues.iter().map(|i| (i.label(), i.number.to_string())).collect();
                let prompt = Prompt {
                    placeholder: format!("{} open issues: pick one", issues.len()),
                    empty_hint: "No issue matches".into(),
                    icon: Some(Lucide::CircleDot),
                    ..Default::default()
                };
                w.ask_with(
                    prompt,
                    items,
                    move |w, answer, window, cx| {
                        let Answer::Picked(n) = answer else { return };
                        let items = vec![("Show".to_string(), "view".to_string()), ("Open on GitHub".to_string(), "web".to_string())];
                        let prompt = Prompt { placeholder: format!("Issue #{n}"), icon: Some(Lucide::CircleDot), ..Default::default() };
                        w.ask_with(
                            prompt,
                            items,
                            move |w, answer, window, cx| match answer {
                                Answer::Picked(v) if v == "view" => w.gh_show(false, n, window, cx),
                                Answer::Picked(_) => w.gh_then(vec!["issue".into(), "view".into(), n, "--web".into()], "Opening…", |_, _, _, _| {}, window, cx),
                                _ => {}
                            },
                            window,
                            cx,
                        );
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    pub(super) fn gh_create_pr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.gh_root(window, cx) else { return };
        let branch = crate::git::run(&root, &["rev-parse", "--abbrev-ref", "HEAD"]).map(|b| b.trim().to_string()).unwrap_or_default();
        if branch.is_empty() || branch == "HEAD" {
            return self.gh_note("Check out a branch first.", true, window, cx);
        }
        let prompt = Prompt {
            placeholder: format!("Pull request title for {branch}, then press Enter"),
            empty_hint: "Pushes the branch to GitHub and opens a pull request".into(),
            free_text: true,
            icon: Some(Lucide::GitPullRequest),
            typed_verb: Some("Create".into()),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            Vec::new(),
            move |w, answer, window, cx| {
                let (Answer::Typed(title) | Answer::Picked(title)) = answer;
                let title = title.trim().to_string();
                if title.is_empty() {
                    return;
                }
                w.gh.busy = Some(format!("Pushing {branch}…"));
                cx.notify();
                let push_root = root.clone();
                let push = cx.background_spawn(async move { crate::git::run(&push_root, &["push", "-u", "origin", "HEAD"]) });
                cx.spawn_in(window, async move |this, cx| {
                    let pushed = push.await;
                    let _ = this.update_in(cx, |w, window, cx| {
                        w.gh.busy = None;
                        if let Err(e) = pushed {
                            return w.gh_note(format!("Couldn't push {branch}: {e}"), true, window, cx);
                        }
                        let args = vec!["pr".into(), "create".into(), "--title".into(), title, "--body".into(), String::new()];
                        w.gh_then(
                            args,
                            "Creating the pull request…",
                            |w, out, window, cx| {
                                let url = github::created_url(&out).unwrap_or_default();
                                w.gh_note(format!("Pull request created. {url}"), false, window, cx);
                            },
                            window,
                            cx,
                        );
                    });
                })
                .detach();
            },
            window,
            cx,
        );
    }

    pub(super) fn gh_create_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gh_root(window, cx).is_none() {
            return;
        }
        let prompt = Prompt {
            placeholder: "Issue title, then press Enter".into(),
            empty_hint: "Next you can add a description".into(),
            free_text: true,
            icon: Some(Lucide::CircleDot),
            typed_verb: Some("Next".into()),
            ..Default::default()
        };
        self.ask_with(
            prompt,
            Vec::new(),
            |w, answer, window, cx| {
                let (Answer::Typed(title) | Answer::Picked(title)) = answer;
                let title = title.trim().to_string();
                if title.is_empty() {
                    return;
                }
                let prompt = Prompt {
                    placeholder: "Description (optional), then press Enter".into(),
                    empty_hint: "Press Enter to create the issue".into(),
                    free_text: true,
                    icon: Some(Lucide::CircleDot),
                    typed_verb: Some("Create".into()),
                    ..Default::default()
                };
                w.ask_with(
                    prompt,
                    vec![("Create without a description".into(), String::new())],
                    move |w, answer, window, cx| {
                        let (Answer::Typed(body) | Answer::Picked(body)) = answer;
                        let args = vec!["issue".into(), "create".into(), "--title".into(), title, "--body".into(), body.trim().to_string()];
                        w.gh_then(
                            args,
                            "Creating the issue…",
                            |w, out, window, cx| {
                                let url = github::created_url(&out).unwrap_or_default();
                                w.gh_note(format!("Issue created. {url}"), false, window, cx);
                            },
                            window,
                            cx,
                        );
                    },
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }
}

#[derive(Default)]
pub struct GitHubState {
    pub busy: Option<String>,
}

impl Workspace {
    /// `--selftest-github`: against a stand-in `gh` (no network, no
    /// account). Writes `$TMPDIR/qstar-github-report.txt`.
    pub(super) fn github_selftest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        use std::time::{Duration, Instant};
        let base = std::env::temp_dir().join(format!("qstar-gh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.canon().unwrap();
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let _ = crate::git::run(&repo, &["init", "-q", "-b", "main"]);
        let log = dir.join("gh-calls.txt");
        let fake = dir.join("gh");
        let script = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
case "$1 $2" in
  "pr list") echo '[{{"number":7,"title":"Fix crash","author":{{"login":"ana"}},"headRefName":"fix","isDraft":false,"reviewDecision":"APPROVED"}},{{"number":8,"title":"Docs","author":{{"login":"bo"}},"headRefName":"docs","isDraft":true,"reviewDecision":""}}]' ;;
  "pr diff") printf 'diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n' ;;
  "issue list") echo '[{{"number":3,"title":"Slow start","author":{{"login":"bo"}},"labels":[{{"name":"bug"}}]}}]' ;;
  "issue view") echo '{{"number":3,"title":"Slow start","author":{{"login":"bo"}},"body":"It takes nine seconds.","state":"OPEN","url":"https://github.com/o/r/issues/3","comments":[]}}' ;;
  "issue create") echo 'https://github.com/o/r/issues/4' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
            log = log.display()
        );
        std::fs::write(&fake, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755));
        }
        unsafe { std::env::set_var("QSTAR_GH", &fake) };
        self.set_root(Some(repo.clone()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report: Vec<(bool, String)> = Vec::new();
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(50)).await;
                }
                false
            }
            let labels = |w: &Workspace, cx: &App| w.palette.as_ref().map(|p| p.read(cx).prompt_labels()).unwrap_or_default();
            let answer = |this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, a: Answer| {
                let _ = this.update_in(cx, |w, window, cx| {
                    if let Some(f) = w.prompt_answer.take() {
                        w.close_palette(window, cx);
                        f(w, a, window, cx);
                    }
                });
            };
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(PullRequests), cx));
            let listed = until(&this, cx, 10, |w, cx| labels(w, cx).len() == 2).await;
            let l = this.update(cx, |w, cx| labels(w, cx)).unwrap_or_default();
            report.push((listed && l[0] == "#7  Fix crash  (ana · fix · approved)", format!("Pull Requests lists them ({l:?})")));
            answer(&this, cx, Answer::Picked("7".into()));
            let actions = until(&this, cx, 5, |w, cx| labels(w, cx).contains(&"Show Changes".to_string())).await;
            report.push((actions, "picking one offers Show Changes, Conversation, Check Out, Open on GitHub".into()));
            answer(&this, cx, Answer::Picked("diff".into()));
            let diff = until(&this, cx, 10, |w, _| w.buffers.iter().any(|b| matches!(&b.kind, super::BufferKind::Diff(_, t) if t == "PR #7"))).await;
            report.push((diff, "Show Changes opens the pull request's diff in a tab".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(Issues), cx));
            let listed = until(&this, cx, 10, |w, cx| labels(w, cx).first().is_some_and(|l| l.starts_with("#3  Slow start"))).await;
            report.push((listed, "Issues lists them with labels".into()));
            answer(&this, cx, Answer::Picked("3".into()));
            let _ = until(&this, cx, 5, |w, cx| labels(w, cx).contains(&"Show".to_string())).await;
            answer(&this, cx, Answer::Picked("view".into()));
            let shown = until(&this, cx, 10, |w, cx| {
                w.active_path().is_some_and(|p| p.ends_with("issue-3.md")) && w.active_editor().is_some_and(|e| e.read(cx).value().contains("It takes nine seconds."))
            })
            .await;
            report.push((shown, "Show opens the issue as Markdown".into()));

            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(CreateIssue), cx));
            let _ = until(&this, cx, 5, |w, _| w.prompt_answer.is_some()).await;
            answer(&this, cx, Answer::Typed("Crash on save".into()));
            let _ = until(&this, cx, 5, |w, cx| labels(w, cx).contains(&"Create without a description".to_string())).await;
            answer(&this, cx, Answer::Typed("Steps: save twice".into()));
            let created = until(&this, cx, 10, |_, _| std::fs::read_to_string(&log).unwrap_or_default().contains("issue create --title Crash on save --body Steps: save twice")).await;
            report.push((created, "Create Issue sends the title and description".into()));

            let calls = std::fs::read_to_string(&log).unwrap_or_default();
            report.push((!calls.contains("unexpected"), format!("only expected gh calls ({} calls)", calls.lines().count())));

            let failed = report.iter().filter(|(ok, _)| !ok).count();
            let mut out = String::new();
            for (ok, line) in &report {
                let line = format!("{} {line}", if *ok { "PASS" } else { "FAIL" });
                log::info!("selftest: {line}");
                out.push_str(&line);
                out.push('\n');
            }
            out.push_str(&format!("{} passed, {failed} failed\n", report.len() - failed));
            let _ = std::fs::write(std::env::temp_dir().join("qstar-github-report.txt"), out);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
