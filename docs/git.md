# Git and visual review

Git is the version history for your designs. Open your repository as a [project folder](./projects.md) and Sheet keeps each design in `designs/<name>/` as readable files. You commit, branch, merge and push them the way you do code. Sheet can create and switch branches for you and otherwise only reads Git.

Designs outside a project save in your library and have undo, but no history.

The first launch after the update shows a short tour of this. To see it again, press `⌘K` and choose **Show version control tour**.

## See and restore commits

Open **History** in a design.

- The first row says whether the design has uncommitted changes and which branch is checked out. Use the split view icon to see what changed since the last commit.
- Below it are the commits that touched this design, newest first, up to 200. The split view icon shows what a commit changed. Use the arrow keys to move between affected frames and Escape to close.
- A dot beside a design's name, on Home and in the design picker, means it has uncommitted changes.
- **Restore** puts the design back as it was in that commit. Git shows the result as an uncommitted change, so you can commit it or discard it. If you had uncommitted edits, Sheet first keeps them as a separate design named "\<name> (unsaved edits)" in the **Library**.

History follows a design when its folder is renamed. The design keeps its current name after a restore.

![Sheet comparing a shared color change on the checkout screen](./images/git-compare.png)

## Work on a branch

Click the branch at the top of the editor to switch, or use your Git client. Sheet lists the 20 most recent branches, writes pending edits to the files first, and shows Git's reason if a switch would overwrite uncommitted changes. The switch applies to the whole checkout, code included. The canvas follows the files. If the other branch doesn't have a design, the project hides it until the files return.

To try an idea, choose **New Branch…** in the same menu. It starts from where you are and takes uncommitted changes along. To drop it, discard the changes in Git.

Each top-level frame is its own file and shared styles are in one place, so two branches that changed different frames usually merge without a conflict.

### Resolve a conflict

When a merge, rebase or cherry-pick leaves a conflict in a design, open **History** and choose **Resolve…**. Sheet merges the two versions layer by layer, so changes to different properties both stay. If both sides changed the same thing, you see the design each way and keep one. If the versions can't be combined, the side you keep replaces the whole design.

Sheet writes the result to the design's files. Stage and commit it in Git to finish the merge. Conflicts from `git stash pop` need to be resolved in the files.

### Let Git merge layers

Git merges design files as text, so two branches that change neighbouring properties of a layer conflict. With Sheet as the merge driver, `git merge`, `git rebase` and `git cherry-pick` combine such changes by layer, the way **Resolve…** does. A file stays conflicted when both sides changed the same thing or when the result would be invalid, such as a layer inside a deleted one. **Resolve…** works on those as before. It keeps the deletion and drops a layer added inside, so to keep that layer, resolve the file in Git.

Choose the files in a `.gitattributes` next to `designs/` and commit it:

```
designs/*/*.json merge=sheet
designs/*/frames/*.json merge=sheet
designs/*/assets/* -text -merge
```

The last line keeps Git from changing image files or writing conflict markers into an SVG.

Then give Git the command, once in each clone. On macOS:

```sh
git config merge.sheet.driver '/Applications/Sheet.app/Contents/MacOS/Sheet git merge-driver %O %A %B %P'
```

On Windows and Linux, use the path of your `sheet` executable. Put double quotes around a path with spaces. Sheet never changes your Git configuration. To turn the driver off, run `git config --unset merge.sheet.driver`. Clones without it merge these files as text.

What it can't do:

- **It only runs where you set it up.** GitHub's merge button merges as text. If a pull request conflicts there, merge its base branch in your clone and push.
- **It sees one file at a time, and only files that both branches changed.** It doesn't notice when one branch deletes a component, layer, image or shared style that the other starts to use, or when both move a layer to different frames. A layer that one branch deletes and the other moves to another frame comes back. If one branch edits a component and the other adds an instance of it, the new instance keeps the old look until the component's next edit. Look over the design in Sheet after a merge. History shows an error if files no longer fit together.
- **It can't put back an image file.** Images with the same contents [share a file](./projects.md#file-versions). If one branch stops using the image and the other adds it again under a new ID, Git deletes the file. The driver marks `document.json` as conflicted, and **Resolve…** writes the file again. Without the driver, the merge can finish with the file missing. Sheet then finds the image in the Git history, and the next edit to the design writes the file again. In a shallow clone, run `git fetch --unshallow` first.
- **It isn't asked about whole frames.** When one branch deletes a frame that the other edits, Git reports the conflict itself and leaves the edited file. Keep it with `git add` or delete it with `git rm`.
- **It doesn't judge related properties.** If your branch sets `margin-left` and the other sets `margin`, both stay. The incoming one comes last, so it wins. If you add a property between others by hand, the ones below it count as set after it. If one branch deletes a property and the other only moves it, it is deleted. If you keep a change over the incoming one in **Resolve…**, a property that the incoming side only moved can go back to its old place.
- **It leaves files it doesn't recognize to Git.** A file from a newer Sheet, or one formatted by hand, merges as text.

If Git can't find the command, it marks the file as conflicted but keeps only your side in it, without conflict markers. Correct the path and run `git checkout --merge -- designs` before you resolve anything.

## Work with an agent

An agent with access to your repository uses Git directly. Call `context` with `{"op":"listDesigns"}` to find each project design’s `files` folder.

For parallel work in separate worktrees, give each its own library:

```sh
export SHEET_DATA_DIR="$(mktemp -d)"
sheet project open "$PWD"
sheet mcp --stdio
```

`sheet project sync` writes and reads all project files once, which is useful just before a commit.

## Compare a pull request

Run from the repository root with both commits and their history available.

```sh
sheet git diff origin/main HEAD /tmp/design-review.html
```

Open the resulting HTML file locally. It compares committed designs under `designs/` since the merge base, including new and removed frames. The report embeds its images and flags unavailable external images. Use a fresh output path each time. This command leaves the checkout and the Sheet library alone.

The [GitHub Actions workflow](../.github/workflows/design-review.yml) builds the renderer from a pinned Sheet commit and checks for the report command. It reads both project revisions as Git objects and links the download in the run summary. You can copy the workflow to another repository. Keep the first checkout pinned to a trusted Sheet commit. The second checkout supplies your project's history.

## Move older checkpoints

Earlier releases wrote chosen versions to `design/<id>/`. The files are in version 1, which Sheet still reads. Move each folder, then open the project in Sheet:

```sh
mkdir -p designs
git mv design/design_8ca5 designs/checkout
```

Open drafts from earlier releases become designs in your **Library**, such as "Checkout (draft: Dark)". Versions saved inside earlier releases no longer appear. The old data stays untouched in `sheet.db`.
