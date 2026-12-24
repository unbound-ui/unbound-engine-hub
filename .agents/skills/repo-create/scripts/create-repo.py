#!/usr/bin/env python3
"""Cross-platform repository creation and bootstrap script for pengj-templates.

Creates a GitHub repository (personal or organization), scaffolds it with
pengj-templates-cli, configures GitHub settings (Issues + delete_branch_on_merge),
applies Matt Pocock engineering skills setup (docs/agents/*, GLOSSARY.md,
docs/adr/, AGENTS.md section, and 5 triage labels), optionally writes a clean
minimal `hello pengj-templates` Rust entrypoint, commits, and pushes.

Zero third-party dependencies (Python 3 standard library only).
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

DEFAULT_LAYERS_SINGLE = "common,just,gate,ci,agent,rust,rust-ci,vscode"
DEFAULT_LAYERS_WORKSPACE = "common,just,gate,ci,agent,rust-workspace,rust-ci,vscode"

MANAGED_LABELS = [
    ("spec", "5319e7", "Parent specification issue", "\u7236\u7ea7\u89c4\u683c\u8bf4\u660e\uff08Spec\uff09issue"),
    ("ticket:feat", "0e8a16", "Implementation ticket: new feature", "\u5b9e\u65bd\u5de5\u5355\uff1a\u65b0\u7279\u6027"),
    ("ticket:fix", "d93f0b", "Implementation ticket: bug fix", "\u5b9e\u65bd\u5de5\u5355\uff1a\u7f3a\u9677\u4fee\u590d"),
    ("ticket:refactor", "1d76db", "Implementation ticket: refactoring", "\u5b9e\u65bd\u5de5\u5355\uff1a\u91cd\u6784"),
    ("ticket:perf", "0052cc", "Implementation ticket: performance optimization", "\u5b9e\u65bd\u5de5\u5355\uff1a\u6027\u80fd\u4f18\u5316"),
    ("ticket:test", "006b75", "Implementation ticket: testing and verification", "\u5b9e\u65bd\u5de5\u5355\uff1a\u6d4b\u8bd5\u4e0e\u95e8\u7981\u9a8c\u6536"),
    ("ticket:docs", "0075ca", "Implementation ticket: documentation and ADR", "\u5b9e\u65bd\u5de5\u5355\uff1a\u6587\u6863\u3001\u672f\u8bed\u8868\u4e0e ADR"),
    ("ticket:chore", "cfd3d7", "Implementation ticket: build, CI, or maintenance", "\u5b9e\u65bd\u5de5\u5355\uff1a\u6784\u5efa\u3001CI \u6216\u7ef4\u62a4"),
    ("wayfinder:map", "5319e7", "Wayfinder decision map", "Wayfinder \u51b3\u7b56\u4e3b\u5730\u56fe"),
    ("wayfinder:research", "0075ca", "Wayfinder research ticket", "Wayfinder \u8c03\u7814\u5de5\u5355"),
    ("wayfinder:prototype", "fbca04", "Wayfinder prototype ticket", "Wayfinder \u539f\u578b\u5de5\u5355"),
    ("wayfinder:grilling", "d876e3", "Wayfinder grilling ticket", "Wayfinder \u8ffd\u95ee\u51b3\u7b56\u5de5\u5355"),
    ("wayfinder:task", "0e8a16", "Wayfinder prerequisite task", "Wayfinder \u524d\u7f6e\u4efb\u52a1\u5de5\u5355"),
    ("bug", "d73a4a", "Standalone bug report", "\u72ec\u7acb\u7f3a\u9677\u62a5\u544a"),
    ("ready-for-human", "fbca04", "Requires human implementation or decision", "\u9700\u4eba\u7c7b\u4eb2\u81ea\u5b9e\u73b0\u6216\u62cd\u677f\uff08\u9ed8\u8ba4\u5de5\u5355\u5f52 Agent\uff09"),
    ("needs-info", "d876e3", "Waiting for more information", "\u4fe1\u606f\u4e0d\u8db3\uff0c\u7b49\u5f85\u8865\u5145"),
    ("needs-triage", "ededed", "Needs maintainer triage", "\u5916\u90e8\u6216\u672a\u6574\u7406 issue\uff0c\u7b49\u5f85\u7ef4\u62a4\u8005\u8bc4\u4f30"),
]

DEPRECATED_LABELS = {
    "enhancement",
    "documentation",
    "duplicate",
    "invalid",
    "question",
    "good first issue",
    "help wanted",
    "accessibility",
    "wontfix",
    "ready-for-agent",
}


def load_token() -> str:
    for env_key in ("GH_TOKEN", "GITHUB_TOKEN"):
        val = os.environ.get(env_key, "").strip()
        if val:
            return val
    token_file = Path.home() / ".config" / "gh_token"
    if token_file.is_file():
        val = token_file.read_text(encoding="utf-8").strip()
        if val:
            return val
    gh_bin = shutil.which("gh")
    if gh_bin:
        res = subprocess.run([gh_bin, "auth", "token"], capture_output=True, text=True)
        if res.returncode == 0 and res.stdout.strip():
            return res.stdout.strip()
    raise RuntimeError(
        "No GitHub token found. Set GH_TOKEN / GITHUB_TOKEN, run `gh auth login`, "
        "or store a token in ~/.config/gh_token."
    )


def github_api(
    method: str,
    path: str,
    token: str,
    payload: dict | None = None,
    allow_status: tuple[int, ...] = (),
) -> tuple[int, dict | list | None]:
    url = f"https://api.github.com{path}"
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers = {
        "Authorization": f"Bearer {token}",
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
        "User-Agent": "pengj-templates-repo-create",
    }
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    try:
        with urllib.request.urlopen(req) as resp:
            body = resp.read().decode("utf-8")
            return resp.status, json.loads(body) if body else None
    except urllib.error.HTTPError as err:
        body = err.read().decode("utf-8", errors="replace")
        if err.code in allow_status:
            try:
                return err.code, json.loads(body) if body else None
            except json.JSONDecodeError:
                return err.code, {"raw": body}
        raise RuntimeError(f"GitHub API {method} {path} failed ({err.code}): {body}") from err


def ensure_github_repo(
    owner: str,
    name: str,
    visibility: str,
    description: str,
    has_issues: bool,
    delete_branch_on_merge: bool,
    token: str,
) -> dict:
    code, existing = github_api("GET", f"/repos/{owner}/{name}", token, allow_status=(404,))
    if code == 200 and isinstance(existing, dict):
        print(f"[repo-create] Repository {owner}/{name} already exists; updating settings.")
    else:
        _, me = github_api("GET", "/user", token)
        assert isinstance(me, dict)
        is_user = me.get("login", "").lower() == owner.lower()
        create_path = "/user/repos" if is_user else f"/orgs/{owner}/repos"
        payload = {
            "name": name,
            "description": description,
            "private": visibility == "private",
            "has_issues": has_issues,
            "auto_init": False,
            "delete_branch_on_merge": delete_branch_on_merge,
        }
        _, existing = github_api("POST", create_path, token, payload=payload)
        assert isinstance(existing, dict)
        print(f"[repo-create] Created GitHub repository: {existing.get('html_url')}")

    # Ensure repo settings match requested configuration
    patch_payload = {
        "has_issues": has_issues,
        "delete_branch_on_merge": delete_branch_on_merge,
    }
    if description:
        patch_payload["description"] = description
    _, updated = github_api("PATCH", f"/repos/{owner}/{name}", token, payload=patch_payload)
    assert isinstance(updated, dict)
    return updated


def ensure_triage_labels(owner: str, name: str, token: str, skill_lang: str = "zh") -> None:
    for label_name, color, desc_en, desc_zh in MANAGED_LABELS:
        desc = desc_zh if skill_lang == "zh" else desc_en
        code, _ = github_api(
            "POST",
            f"/repos/{owner}/{name}/labels",
            token,
            payload={"name": label_name, "color": color, "description": desc},
            allow_status=(422,),
        )
        if code == 422:
            github_api(
                "PATCH",
                f"/repos/{owner}/{name}/labels/{label_name}",
                token,
                payload={"color": color, "description": desc},
                allow_status=(404,),
            )
    _, existing = github_api("GET", f"/repos/{owner}/{name}/labels?per_page=100", token)
    if isinstance(existing, list):
        for lb in existing:
            lb_name = lb.get("name", "")
            lower = lb_name.lower()
            if lower.startswith("autorelease:"):
                continue
            if lower in DEPRECATED_LABELS:
                github_api(
                    "DELETE",
                    f"/repos/{owner}/{name}/labels/{urllib.request.quote(lb_name, safe='')}",
                    token,
                    allow_status=(404,),
                )
    print(f"[repo-create] Ensured {len(MANAGED_LABELS)} managed labels ({skill_lang}) on {owner}/{name}.")


def apply_matt_setup(repo_dir: Path, owner: str, name: str, skill_lang: str) -> None:
    docs_agents = repo_dir / "docs" / "agents"
    docs_adr = repo_dir / "docs" / "adr"
    docs_agents.mkdir(parents=True, exist_ok=True)
    docs_adr.mkdir(parents=True, exist_ok=True)

    full_name = f"{owner}/{name}"
    if skill_lang == "en":
        issue_tracker_md = (
            f"# Issue Tracker\n\n"
            f"- **Backend**: GitHub Issues (`{full_name}`)\n"
            f"- **CLI**: `gh issue list|view|create|edit|comment|close`\n"
            f"- **Treat PRs as incoming requests**: no\n"
        )
        triage_labels_md = (
            "# Triage Labels\n\n"
            "| Role | Label |\n"
            "| :--- | :--- |\n"
            "| `needs-triage` | `needs-triage` |\n"
            "| `needs-info` | `needs-info` |\n"
            "| `ready-for-human` | `ready-for-human` |\n"
        )
        domain_md = (
            "# Domain Docs\n\n"
            "- **Layout**: `single-context`\n"
            "- **Glossary**: `GLOSSARY.md`\n"
            "- **ADRs**: `docs/adr/`\n"
        )
        glossary_md = (
            f"# {name} Glossary\n\n"
            "Canonical domain terminology and invariants for this repository.\n"
        )
        agent_skills_block = (
            "\n## Agent skills\n\n"
            "### Issue tracker\n\n"
            f"Issues live in GitHub Issues (`{full_name}`), managed via `gh` CLI. See `docs/agents/issue-tracker.md`.\n\n"
            "### Triage labels\n\n"
            "Workflow readiness uses GitHub native Issue Status (`Backlog` / `Todo` / `In progress` / `In review`); exception triage labels are `needs-triage` / `needs-info` / `ready-for-human`. See `docs/agents/triage-labels.md`.\n\n"
            "### Domain docs\n\n"
            "single-context layout: `GLOSSARY.md` at repository root + `docs/adr/`. See `docs/agents/domain.md`.\n"
        )
    else:
        issue_tracker_md = (
            f"# Issue \u8ddf\u8e2a\u5668\n\n"
            f"- **\u540e\u7aef**\uff1aGitHub Issues\uff08`{full_name}`\uff09\n"
            f"- **CLI**\uff1a\u7edf\u4e00\u4f7f\u7528 `gh issue list|view|create|edit|comment|close` \u64cd\u4f5c\n"
            f"- **\u5c06 PR \u4f5c\u4e3a\u8bf7\u6c42\u5165\u53e3**\uff1ano\n"
        )
        triage_labels_md = (
            "# \u5206\u8bca\u6807\u7b7e\u8bcd\u6c47\u8868\n\n"
            "| \u89c4\u8303\u89d2\u8272 | \u5b9e\u9645\u6807\u7b7e\u540d |\n"
            "| :--- | :--- |\n"
            "| `needs-triage` | `needs-triage` |\n"
            "| `needs-info` | `needs-info` |\n"
            "| `ready-for-human` | `ready-for-human` |\n"
        )
        domain_md = (
            "# \u9886\u57df\u6587\u6863\u5e03\u5c40\n\n"
            "- **\u5e03\u5c40**\uff1a`single-context`\uff08\u5355\u4e0a\u4e0b\u6587\uff09\n"
            "- **\u672f\u8bed\u8868**\uff1a\u4ed3\u5e93\u6839\u76ee\u5f55 `GLOSSARY.md`\n"
            "- **\u67b6\u6784\u51b3\u7b56\u8bb0\u5f55\uff08ADR\uff09**\uff1a`docs/adr/`\n"
        )
        glossary_md = (
            f"# {name} \u672f\u8bed\u8868\n\n"
            "\u8bb0\u5f55\u672c\u4ed3\u5e93\u6838\u5fc3\u9886\u57df\u672f\u8bed\u4e0e\u4e0d\u53d8\u91cf\u5b9a\u4e49\u3002\n"
        )
        agent_skills_block = (
            "\n## Agent skills\n\n"
            "### Issue tracker\n\n"
            f"Issue \u5b58\u653e\u5728\u672c\u4ed3\u5e93\u7684 GitHub Issues\uff08`{full_name}`\uff09\uff0c\u7edf\u4e00\u7528 `gh` CLI \u64cd\u4f5c\u3002\u8be6\u89c1 `docs/agents/issue-tracker.md`\u3002\n\n"
            "### Triage labels\n\n"
            "\u5de5\u4f5c\u6d41\u72b6\u6001\u7531 GitHub \u539f\u751f Issue Status\uff08`Backlog` / `Todo` / `In progress` / `In review`\uff09\u627f\u8f7d\uff0c\u4f8b\u5916\u5206\u8bca\u6807\u7b7e\u4e3a `needs-triage` / `needs-info` / `ready-for-human`\u3002\u8be6\u89c1 `docs/agents/triage-labels.md`\u3002\n\n"
            "### Domain docs\n\n"
            "single-context \u5e03\u5c40\uff1a\u4ed3\u5e93\u6839\u76ee\u5f55 `GLOSSARY.md` + `docs/adr/`\u3002\u8be6\u89c1 `docs/agents/domain.md`\u3002\n"
        )

    (docs_agents / "issue-tracker.md").write_text(issue_tracker_md, encoding="utf-8")
    (docs_agents / "triage-labels.md").write_text(triage_labels_md, encoding="utf-8")
    (docs_agents / "domain.md").write_text(domain_md, encoding="utf-8")
    gitkeep = docs_adr / ".gitkeep"
    if not any(docs_adr.iterdir()):
        gitkeep.write_text("", encoding="utf-8")
    glossary_path = repo_dir / "GLOSSARY.md"
    if not glossary_path.exists():
        glossary_path.write_text(glossary_md, encoding="utf-8")

    agents_md = repo_dir / "AGENTS.md"
    if agents_md.exists():
        content = agents_md.read_text(encoding="utf-8")
        if "## Agent skills" not in content:
            agents_md.write_text(content.rstrip() + "\n" + agent_skills_block, encoding="utf-8")


def write_blank_hello_main(repo_dir: Path, skill_lang: str) -> None:
    main_rs = repo_dir / "src" / "main.rs"
    if not main_rs.parent.exists():
        return
    if skill_lang == "en":
        source = (
            "/// Returns the default greeting banner for the blank template repository.\n"
            "fn greeting() -> &'static str {\n"
            "    \"hello pengj-templates\"\n"
            "}\n\n"
            "fn main() {\n"
            "    println!(\"{}\", greeting());\n"
            "}\n\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use super::greeting;\n\n"
            "    #[test]\n"
            "    fn greeting_returns_expected_message() {\n"
            "        assert_eq!(greeting(), \"hello pengj-templates\");\n"
            "    }\n"
            "}\n"
        )
    else:
        source = (
            "/// \u8fd4\u56de\u7a7a\u767d\u6a21\u677f\u4ed3\u5e93\u7684\u9ed8\u8ba4\u95ee\u5019\u8f93\u51fa\u3002\n"
            "fn greeting() -> &'static str {\n"
            "    \"hello pengj-templates\"\n"
            "}\n\n"
            "fn main() {\n"
            "    println!(\"{}\", greeting());\n"
            "}\n\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use super::greeting;\n\n"
            "    #[test]\n"
            "    fn greeting_returns_expected_message() {\n"
            "        assert_eq!(greeting(), \"hello pengj-templates\");\n"
            "    }\n"
            "}\n"
        )
    main_rs.write_text(source, encoding="utf-8")


def run_cmd(cmd: list[str], cwd: Path | None = None) -> None:
    print(f"[repo-create] $ {' '.join(cmd)}")
    subprocess.run(cmd, cwd=cwd, check=True)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Create and bootstrap a new GitHub repository with pengj-templates."
    )
    parser.add_argument("--owner", required=True, help="GitHub user or organization login")
    parser.add_argument("--name", required=True, help="Repository name (kebab-case recommended)")
    parser.add_argument(
        "--visibility",
        choices=["public", "private"],
        default="public",
        help="Repository visibility (default: public)",
    )
    parser.add_argument("--description", default="", help="Short GitHub repository description")
    parser.add_argument(
        "--layers",
        default="",
        help="Comma-separated pengj-templates layers (defaults to Rust single-crate full stack)",
    )
    parser.add_argument(
        "--workspace",
        action="store_true",
        help="Use rust-workspace default layers when --layers is omitted",
    )
    parser.add_argument("--edition", default="2024", help="Rust edition (default: 2024)")
    parser.add_argument("--channel", default="nightly-2026-12-15", help="Rust toolchain channel (default: nightly-2026-12-15)")
    parser.add_argument("--chinese", action="store_true", help="Enable Chinese programming mode")
    parser.add_argument(
        "--skill-lang",
        choices=["zh", "en"],
        default="zh",
        help="Documentation and skill language (default: zh)",
    )
    parser.add_argument(
        "--no-commit-zh",
        action="store_true",
        help="Require English commit subjects instead of Chinese",
    )
    parser.add_argument(
        "--commit-and-push",
        action="store_true",
        help="Enable pre-response commit-and-push gate in AGENTS.md",
    )
    parser.add_argument(
        "--matt-setup",
        action="store_true",
        default=True,
        help="Apply Matt Pocock engineering skills setup (default: enabled)",
    )
    parser.add_argument(
        "--no-matt-setup",
        dest="matt_setup",
        action="store_false",
        help="Skip Matt Pocock engineering skills setup",
    )
    parser.add_argument(
        "--delete-branch-on-merge",
        action="store_true",
        default=True,
        help="Enable automatic head branch deletion after PR merge (default: enabled)",
    )
    parser.add_argument(
        "--no-delete-branch-on-merge",
        dest="delete_branch_on_merge",
        action="store_false",
        help="Disable automatic branch deletion on merge",
    )
    parser.add_argument(
        "--blank-hello",
        action="store_true",
        default=True,
        help="Write a minimal `hello pengj-templates` src/main.rs with a unit test (default: enabled)",
    )
    parser.add_argument(
        "--no-blank-hello",
        dest="blank_hello",
        action="store_false",
        help="Keep default template src/main.rs",
    )
    parser.add_argument("--output", default=".", help="Parent directory for the new local repository")
    parser.add_argument("--cli", default="pengj-templates-cli", help="Path to pengj-templates-cli binary")
    parser.add_argument("--templates-dir", default="", help="Optional explicit templates directory")
    parser.add_argument("--push", action="store_true", help="Initialize git, commit, and push to origin/main")
    parser.add_argument("--skip-github", action="store_true", help="Skip GitHub remote creation/API calls")
    parser.add_argument("--dry-run", action="store_true", help="Print planned actions without making changes")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    layers = args.layers or (DEFAULT_LAYERS_WORKSPACE if args.workspace else DEFAULT_LAYERS_SINGLE)
    output_dir = Path(args.output).resolve()
    repo_dir = output_dir / args.name

    cli_cmd = [args.cli]
    if args.templates_dir:
        cli_cmd.extend(["--templates", args.templates_dir])
    cli_cmd.extend(
        [
            "create",
            args.name,
            "--layers",
            layers,
            "--edition",
            args.edition,
            "--channel",
            args.channel,
            "--skill-lang",
            args.skill_lang,
            "--output",
            str(output_dir),
        ]
    )
    if args.chinese:
        cli_cmd.append("--chinese")
    if args.no_commit_zh:
        cli_cmd.append("--no-commit-zh")
    if args.commit_and_push:
        cli_cmd.append("--commit-and-push")

    if args.dry_run:
        print(json.dumps(
            {
                "repo": f"{args.owner}/{args.name}",
                "visibility": args.visibility,
                "layers": layers.split(","),
                "edition": args.edition,
                "channel": args.channel,
                "skill_lang": args.skill_lang,
                "commit_zh": not args.no_commit_zh,
                "matt_setup": args.matt_setup,
                "delete_branch_on_merge": args.delete_branch_on_merge,
                "blank_hello": args.blank_hello,
                "repo_dir": str(repo_dir),
                "cli_cmd": cli_cmd,
                "push": args.push,
            },
            indent=2,
        ))
        return 0

    token = ""
    if not args.skip_github:
        token = load_token()
        ensure_github_repo(
            owner=args.owner,
            name=args.name,
            visibility=args.visibility,
            description=args.description,
            has_issues=True,
            delete_branch_on_merge=args.delete_branch_on_merge,
            token=token,
        )

    output_dir.mkdir(parents=True, exist_ok=True)
    run_cmd(cli_cmd)

    if args.matt_setup:
        apply_matt_setup(repo_dir, args.owner, args.name, args.skill_lang)
        if not args.skip_github:
            ensure_triage_labels(args.owner, args.name, token, args.skill_lang)

    if args.blank_hello:
        write_blank_hello_main(repo_dir, args.skill_lang)

    if args.push:
        if not (repo_dir / ".git").exists():
            run_cmd(["git", "init", "-b", "main"], cwd=repo_dir)
        remote_url = f"https://github.com/{args.owner}/{args.name}.git"
        res = subprocess.run(["git", "remote", "get-url", "origin"], cwd=repo_dir, capture_output=True)
        if res.returncode != 0:
            run_cmd(["git", "remote", "add", "origin", remote_url], cwd=repo_dir)
        else:
            run_cmd(["git", "remote", "set-url", "origin", remote_url], cwd=repo_dir)
        run_cmd(["git", "add", "-A"], cwd=repo_dir)
        commit_msg = (
            "chore(repo): initialize repository from pengj-templates"
            if args.no_commit_zh
            else "chore(repo): \u57fa\u4e8e pengj-templates \u521d\u59cb\u5316\u4ed3\u5e93"
        )
        run_cmd(["git", "commit", "-m", commit_msg], cwd=repo_dir)
        run_cmd(["git", "push", "-u", "origin", "main"], cwd=repo_dir)

    print(f"[repo-create] Completed: {repo_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())