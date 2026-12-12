---
name: ship-ticket
description: Takes a GitHub issue in this repository from reading it to a merged pull request, without asking for approval. Use when asked to pick up, start, build, fix or finish a ticket or issue, for a bare issue number such as "#14" or "do 14", for "next ticket" or "work through the backlog", and when a finished change still has to be committed, pushed, opened as a pull request or merged.
---

# Ship a ticket

The owner is not watching. Finish the ticket, or leave it in a state that the next agent can continue from.

## 1. Pick

```bash
git fetch --prune
gh issue view <number> --comments
gh pr list --state open
git worktree list
```

Without a number, take an open `bug` first, then the oldest issue that no open pull request covers. Skip an issue that another agent works on: it has an open pull request, a branch with its number, or a comment that says so. Skip checks that need the owner's account or screen.

Read the code the ticket names before trusting its description. If the problem is already solved on `master`, close the issue with the commit that solved it.

Post one comment, "Working on this in `<branch>`.", so that two agents do not build the same thing.

## 2. Branch

Branch from `origin/master`, named `fix/<number>-<words>` or `feat/<number>-<words>`.

Use the main checkout only when it is clean and no other session works in it. Otherwise make a worktree:

```bash
git worktree add -b feat/14-copy-message ../<folder> origin/master
```

A worktree has no build cache. A build there compiles everything again, so leave compiling to CI.

Do not stack pull requests. Merging a stacked one puts the work in its parent branch and not in `master`, which has happened here. When a ticket needs unmerged work, finish and merge that first, or take another ticket.

## 3. Build it

- Load `build-ui` for anything visible.
- Do what "Done when" says and no more. Create an issue for anything else you find.
- Copy the pattern of the nearest existing feature.
- Hand searches and mechanical edits to a cheaper subagent, as `CLAUDE.md` describes.

## 4. Check it yourself

Read the full diff once, as if someone else wrote it:

- Does every "Done when" line hold? Point to the code for each.
- Can anything block the window thread?
- What happens when the chat changes, the app closes or the account logs out while background work runs? A late result must not end up in another chat.
- Does it work with the keyboard alone, in both themes, and with large text?
- Can message content reach a log or a plain file?
- Does a database change also work on a database from the previous version?

Then run `rustfmt --edition 2024 --check` on the changed files. Compare with `master` first, because some files are not formatted by rustfmt. Only fix lines you changed.

Use `try-window` when the result is visible and you cannot be sure from the code. That is the one local build a ticket may have.

Update `src/about.rs` when the app covers more of WhatsApp than before, and `README.md` when usage changes. Leave the version and `CHANGELOG.md` for a release.

## 5. Pull request

One commit, with a subject of about 50 to 70 characters, such as `feat: copy the text of a message`. Check that neither the commit nor the pull request mentions an AI tool:

```bash
git log origin/master..HEAD --format='%an %ae%n%B' | grep -i claude
git push -u origin HEAD
gh pr create --base master --title "<subject>" --body "<text>"
```

The text is a few plain sentences: what changed for someone who uses the app, choices you made, and what was not checked. End with `Closes #<number>`.

## 6. Merge

CI takes about ten minutes. Wait for it with the pull request watch tool of your environment, or run `gh pr checks <number> --watch` in the background. Do not poll in a loop.

- **CI fails:** read `gh run view <id> --log-failed`, fix the cause and push again. After three failed attempts on the same problem, do one local check to see all errors at once.
- **A review bot comments:** fix what is right, and answer in one line what is not. A skipped or unpaid bot does not block.
- **`master` moved:** rebase when there are conflicts, and read the conflicting change before resolving it.

Merge only when `check-and-test` is green for the latest commit:

```bash
gh pr merge <number> --squash --delete-branch --match-head-commit "$(git rev-parse HEAD)"
git fetch && git branch -r --contains "$(gh pr view <number> --json mergeCommit --jq .mergeCommit.oid)"
```

The last command must list `origin/master`. If it does not, the work is not shipped.

Remove your own worktree with `git worktree remove <path>` and delete your own local branch by its exact name.

## 7. Report

A few lines: the ticket, what works now, the merged pull request, choices you made, and anything left unchecked. If you were asked for more than one ticket, start the next one.

## When you are stuck

Leave the branch pushed and the pull request as a draft. Comment on the issue with what you tried and the one thing that is missing. Then take the next ticket.
