# Git and visual review

Sheet keeps your working canvas, undo history, comments and drafts in the local library. You can compare saved versions without installing Git. To share a design with a codebase, write a named version to a Git checkout.

![Sheet comparing a shared color change on the checkout screen](./images/git-compare.png)

## Share a design

1. Open **History** and save a version with a short description.
2. Choose **Git repository → Connect…**. Search your GitHub repositories, paste a clone URL, or choose a local checkout. Git must be installed.
3. Click **Write version to Git folder**. Sheet writes the latest saved version of the active design or draft. Any newer canvas edits stay local.
4. Review the changes in your Git client and commit the design folder alongside your code. For a separate design commit, choose **… → Commit only this design** in History. Sheet uses the version name, respects Git hooks and signing, and leaves unrelated staged work alone.
5. Push the branch and open a pull request in your Git client or [authorize your agent to publish it](#work-with-an-agent).

**Commit only this design** uses Git’s `hook run` command. If a hook changes the staged files, Sheet stops before moving the branch. Review the hook’s changes in your Git client. A failed post-commit hook is reported with the commit ID because the commit already exists.

### Choose a repository

![Connect repository with search and read-only status](./images/git-picker.png)

- **GitHub** uses the active GitHub.com account in GitHub CLI. Sign in with `gh auth login` and refresh if needed. Search by owner or name, then click a result or press Return. Archived, disabled and read-only repositories are unavailable.
- **Repository URL** accepts HTTPS and Git SSH links such as `https://github.com/team/site` and `git@github.com:team/site.git`. Use your Git credentials or SSH key. Keep tokens out of the URL.
- **Choose local folder…** connects an existing checkout or worktree on its current branch, including while offline.

For a remote, Sheet creates a shallow checkout of the default branch under `repositories/` beside your library. Only `design/` appears in the working tree. Use **… → Copy checkout path** to open it in a Git client. Reconnecting preserves local commits. Connecting never publishes a design. Choose a local checkout if you need another branch or full history.

### Files in Git

For example, a project with one design might contain these files.

```text
design/design_8ca5/
  document.json
  styles.json
  components.json
  instances.json
  frames/root-checkout.json
  frames/root-payment.json
  assets/root-asset_71c4
```

The folder name comes from the design ID. A rename keeps the same paths. Each frame file holds a top-level layer and its descendants. Shared styles stay in one place, so changing a variable can produce a one-line diff even when it affects several screens. Referenced library images travel with the design. Check the content, including linked component source and image URLs, before sharing it.

Keep unrelated files outside the design folder. A checkpoint can contain up to 512 MiB. Sheet refuses to replace a changed folder or write onto a different branch. If files are already staged, ignored or conflicted, use your Git client to finish the commit. **Disconnect** removes only the local connection.

## Review a branch

Choose **File → Open Design from Git…**. Select a checkout or, for a project with multiple designs, the specific folder under `design/`. The first open creates a local design. Open the base branch first if you want to review a feature branch against it.

After a pull or branch switch, return to **History**. Choose **Review changes from Git** or **Open current branch**. You can also open a different worktree from the File menu. Incoming edits open in a draft. For diverged branches, Sheet reads the common ancestor from Git so edits made on Main since the fork survive review. Keep both local branch refs and their shared history available.

- Use the split view icon to see a draft against its starting point or a version against its predecessor. The oldest version compares against the current canvas. Use the arrow keys to move between affected frames and Escape to close.
- Choose **Review** to resolve conflicts and apply the draft to Main. Applying a draft saves a local version. Git merges and pushes remain separate.
- To work on an earlier Git commit, create a local branch at that commit and open it in Sheet. Resolve Git conflict markers before opening.

## Work with an agent

For a connected design, start with `gitStatus`. For an isolated checkout, check out the branch you intend to edit. Use a separate data directory for each checkout and pass it to both the CLI and the MCP subprocess. This shell example uses `jq`.

```sh
export SHEET_DATA_DIR="$(mktemp -d)"
checkout=$(sheet git open "$PWD")
design_id=$(printf '%s\n' "$checkout" | jq -er '.designId')
draft_id=$(printf '%s\n' "$checkout" | jq -r '.draftId // empty')
```

Start the agent's stdio server with `sheet mcp --stdio` in that environment. Include `designId` and, when present, `draftId` in each MCP call. Read the document and revision with `getWebDocument`, edit through `applyWebTransaction`, verify the preview and call `commitVersion` with a message.

### Publish through MCP

Only the desktop app and CLI can choose a repository. In an initialized MCP session, use `gitStatus` to read its branch, checked-out branch, state, head SHA and remote names. Each Git change requires user authorization, `confirmed: true` and the returned `targetId` as `expectedTarget`. Use the connected `branch` as `expectedBranch` when publishing.

Pushes and pull requests each require a one-time review. The first call stops before publication. Check the agent, checkout, destination, credentials, branch and commit in Sheet, then choose **Allow once** or **Decline**. With Sheet closed, run `sheet git approve` in your own interactive terminal using the same library. After approval the agent repeats the same call in the same session within five minutes of the request. A failed attempt consumes approval.

Sheet pins the reviewed URL for the push with a temporary remote that exists only for that command. If you maintain a pre-push hook, use its second argument for the destination URL. Its first argument is the temporary name.

Use `version.id` from `commitVersion`. If it returns `committed: false`, use `listVersions` to identify the intended checkpoint. Stop if you cannot identify it. When `gitStatus.versionId` matches, skip the write for `written` and go straight to reviewing outgoing commits for `committed`.

1. **Write** with `writeGitVersion` using that `versionId`. Review the diff and check `gitStatus` again.
2. **Commit** with `commitGitVersion` only for the same version ID in the `written` state. This commits only the design and returns the full `head` SHA. To include code in the same commit, use your Git client after the write.
3. **Push** with `pushGitBranch` using `expectedHead` and a named `remote`. A push shares the branch history, including code. Sheet pushes the reviewed SHA to the same branch name without forcing. GitHub.com over HTTPS uses the signed-in GitHub CLI account. SSH and other HTTPS hosts use the checkout's Git credentials.
4. **Open a draft PR** with `createGitPullRequest`, passing the same `remote`, `expectedHead`, a different `base` branch, `title` and optional `body`. This requires GitHub CLI (`gh`) signed in to GitHub.com and a pushed branch on the same repository. [GitHub resolves a live branch when creating a PR](https://docs.github.com/en/rest/pulls/pulls#create-a-pull-request). Sheet verifies the head before the request and checks the returned draft. If the branch moves during creation, a draft may already exist at another commit. Inspect the returned link before retrying or marking it ready.

After your Git client pulls changes or switches branches, call `openGitChanges` with `checkedOutBranch` as `expectedBranch`. Review the returned draft with `compareBranch`. For a proposed rename, pass its `expectedMainName` back to `applyBranch` along with both reviewed revisions.

### If a Git action fails

Sheet stops the action and shows the error on the active canvas. Agents receive the same reason. Local editing and local commits can continue offline. If a push or PR request times out, check the remote branch or open PRs before retrying. The server may have accepted the request before the connection dropped.

- For an access error, check the repository address, Git credentials or SSH key, and write permissions. PR creation also needs a signed-in GitHub CLI.
- For a rejected push, fetch and review incoming commits in your Git client. Use a feature branch if the target is protected.
- For a busy checkout, finish the active Git operation. Resolve conflicts and refresh Git status in History before trying again.
- If Sheet closes during a checkpoint write, reopen the same library with the checkout available. Sheet restores the previous files when the library update was interrupted and keeps the new files when it completed. If another tool changed the files or took a Git lock, inspect the recovery folder under `design/.sheet-write-…` before retrying. Your saved version remains in the library.

### Write from the shell

As an alternative to `writeGitVersion`, paste the successful tool's one-line JSON result when prompted. This accepts either the decoded tool result or its full stdio response.

```sh
printf 'Paste the commitVersion result and press Return\n'
IFS= read -r checkpoint
version_id=$(printf '%s\n' "$checkpoint" | jq -er '
  (if .result then .result.content[0].text | fromjson else . end)
  | select(.committed == true) | .version.id | strings | select(length > 0)
') && sheet git write "${design_id:?Open a checkout first}" "$version_id" ${draft_id:+"$draft_id"} &&
  git status --short
```

To link an existing design, use `sheet git connect "$design_id" "$PWD"` with the same optional draft ID. The standalone `sheet-mcp` executable accepts the same `git` commands.

## Compare a pull request

Run from the repository root with both commits and their history available.

```sh
sheet git diff origin/main HEAD /tmp/design-review.html
```

Open the resulting HTML file locally. It compares committed designs since the merge base, including new and removed frames. The report embeds its images and flags unavailable external images. Use a fresh output path each time. This command leaves the checkout and the Sheet library alone.

The [GitHub Actions workflow](../.github/workflows/design-review.yml) builds the renderer from a pinned Sheet commit and checks for the report command. It reads both project revisions as Git objects and links the download in the run summary. You can copy the workflow to another repository. Keep the first checkout pinned to a trusted Sheet commit. The second checkout supplies your project's history.
