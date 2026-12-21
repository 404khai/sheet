# Git and visual review

Sheet keeps your working canvas, undo history, comments and drafts in the local library. You can compare saved versions without installing Git. To share a design with a codebase, write a named version to a Git checkout.

![Sheet comparing a shared color change on the checkout screen](./images/git-compare.png)

## Share a design

1. Open **History** and save a version with a short description.
2. Choose **Git repository → Connect…** and select a trusted local repository or worktree with a branch checked out. Git must be on your path.
3. Click **Write version to Git folder**. Sheet writes the latest saved version of the active design or draft. Any newer canvas edits stay local.
4. Review the changes in your Git client and commit the design folder alongside your code. For a separate design commit, choose **… → Commit only this design** in History. Sheet uses the version name, respects Git hooks and signing, and leaves unrelated staged work alone.
5. Push the branch and open a pull request in your usual Git client.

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

Check out the branch you intend to edit. Use an isolated data directory for each agent checkout and pass it to both the CLI and the MCP subprocess.

```sh
export SHEET_DATA_DIR="$(mktemp -d)"
sheet git open "$PWD"
```

The command returns `designId` and `draftId`. Start the agent's stdio server with `sheet mcp --stdio` in that environment. Read the document and revision with `getWebDocument`, edit through `applyWebTransaction` and verify the result with a preview. Call `commitVersion` with a message. Include the returned draft ID in each call when present.

Use `version.id` from the successful commit to write the checkpoint. Append the draft ID as the final argument when working on a draft.

```sh
sheet git write "$design_id" "$version_id"
git diff --stat
```

To link a design that already exists locally, use `sheet git connect "$design_id" "$PWD"` with the same optional draft ID. The standalone `sheet-mcp` executable accepts the same `git` commands. Directory access stays in the CLI and desktop app.

## Compare a pull request

Run from the repository root with both commits and their history available.

```sh
sheet git diff origin/main HEAD /tmp/design-review.html
```

Open the resulting HTML file locally. It compares committed designs since the merge base, including new and removed frames. The report embeds its images and flags unavailable external images. Use a fresh output path each time. This command leaves the checkout and the Sheet library alone.

The [GitHub Actions workflow](../.github/workflows/design-review.yml) builds Sheet from the base branch, reads the pull request as Git objects, then links the downloadable report in the run summary. To reuse it in another repository, set the **first** checkout's `repository` to `DeepanshuMishraa/sheet` and its `ref` to a trusted Sheet commit containing this feature. The second checkout supplies your project's history.
