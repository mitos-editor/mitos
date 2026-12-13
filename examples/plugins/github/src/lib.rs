mod status;

use mitos_plugin::{Context, PickerAction, PickerItem, Plugin, Result};
use serde::Deserialize;

use status::{Status, CHECK_COUNTS};

fn setup(editor: &mut Plugin) {
    let issues = editor.picker(
        "issues",
        |ctx, args, query| search(ctx, "issue", args, query),
        open_in_browser,
    );
    editor.command("issues", "Browse GitHub issues", move |ctx, args| {
        validate_repo(args)?;
        ctx.open_picker(&issues, "GitHub Issues", args)
    });

    let pull_requests = editor.picker(
        "pull-requests",
        |ctx, args, query| search(ctx, "pr", args, query),
        open_in_browser,
    );
    editor.command(
        "pull-requests",
        "Browse GitHub pull requests",
        move |ctx, args| {
            validate_repo(args)?;
            ctx.open_picker(&pull_requests, "GitHub Pull Requests", args)
        },
    );
}

mitos_plugin::export!(setup);

fn validate_repo(args: &[String]) -> Result {
    if args.len() > 1 {
        return Err("pass at most one repository as OWNER/REPO".into());
    }
    Ok(())
}

fn search(ctx: &Context, kind: &str, args: &[String], query: &str) -> Result<Vec<PickerItem>> {
    let query = query.trim();
    let search = format!("--search={query}");
    let mut argv = vec!["gh", kind, "list", "--limit=50"];
    if kind == "pr" {
        argv.extend([
            "--json=number,title,state,url,isDraft,statusCheckRollup,reviewDecision",
            "--jq",
            CHECK_COUNTS,
        ]);
    } else {
        argv.push("--json=number,title,state,url");
    }
    let repo = args.first().map(|name| format!("--repo={name}"));
    if let Some(repo) = &repo {
        argv.push(repo);
    }
    if !query.is_empty() {
        argv.extend(["--state=all", &search]);
    }

    let output = ctx.run_process(&argv)?;
    if output.exit_code != Some(0) {
        let detail = output.stderr.lines().find(|line| !line.trim().is_empty());
        return Err(detail
            .unwrap_or("GitHub CLI failed to list results")
            .to_owned());
    }
    let records: Vec<GitHubItem> = serde_json::from_str(&output.stdout)
        .map_err(|error| format!("reading GitHub results: {error}"))?;
    Ok(records.into_iter().map(GitHubItem::into_row).collect())
}

fn open_in_browser(_: &Context, _: &[String], url: &str) -> Result<Option<PickerAction>> {
    Ok(Some(PickerAction::OpenUrl(url.to_owned())))
}

#[derive(Deserialize)]
struct GitHubItem {
    number: u64,
    title: String,
    state: String,
    url: String,
    #[serde(flatten)]
    status: Status,
}

impl GitHubItem {
    fn into_row(self) -> PickerItem {
        let title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        PickerItem {
            id: self.url,
            label: format!("#{} {title}", self.number),
            details: self.status.details(&self.state),
        }
    }
}
