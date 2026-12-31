# Project folders

Open the folder you are building in and Sheet keeps its designs there as files, next to your source.

```
portfolio/
  src/
  designs/
    home-page/
      document.json     name, pages, image list
      styles.json       shared styles and variables
      components.json
      instances.json
      frames/           one file per top-level frame
      assets/           one file per distinct image, named after its contents
```

## Open a project

Choose **Open Folder…** on Home or in the File menu, or run `sheet project open <folder>`. Any folder works; it doesn't need to be a Git repository. The project picker at the top changes between projects, on Home and in the editor. New designs go into the project on screen. In **Library** they stay outside any project.

**Close \<project\>** in the picker on Home takes the project out of Sheet. The folder and its files stay as they are, and your library keeps a copy of each design. Open the folder again to pick up where you left off.

To move an existing design in, open its **…** menu and choose **Add to \<project\>**.

## Saving

Everything saves as you edit, and `⌘S` confirms the folder. To keep a point you can return to, commit in Git, with your code. Sheet has no versions of its own and doesn't commit for you.

The top of the editor reads **project / design / branch**. Click a part to switch it. Choosing a project opens its latest design, and new designs join the project on screen. Home shows **project / branch** the same way. **Library** holds the designs outside any project; `⌘K` searches every project. On Windows and Linux the design part is the tab strip.

On macOS, the design menu also shows the folder in Finder or copies its path. In narrow windows it holds the project and branch switchers too.

## How syncing works

- Sheet writes the design to files shortly after each edit. It never stages, commits or pushes; use your Git client.
- **Files win.** When files change outside Sheet, the canvas loads them. Edits that had not reached the files yet are kept as a separate design named "\<name> (unsaved edits)" in the **Library**.
- Renaming a design renames its folder. A folder you rename by hand keeps your name until the design is next renamed.
- If a branch doesn't have a design, the project hides it until the files return. Its copy shows in the **Library** meanwhile, and **History → Write files again** puts it on the current branch.
- Files Sheet can't read are never overwritten while syncing. History shows the problem and syncing resumes once it is fixed. After a merge conflict, [**Resolve…**](./git.md#resolve-a-conflict) in History replaces them with the side you keep.
- Sheet waits while Git holds its index lock.
- **Delete forever** also deletes the files Sheet wrote. Other files in the folder stay.

Syncing runs while the app or `sheet mcp` is open. `sheet project sync` runs it once.

## File versions

`format` in `document.json` is the version of a design's files. New designs use version 2. Compared with version 1:

- Images with the same contents share one file, `assets/sha256-<hash>`. In version 1, every image has a file named after its ID.
- A layer's ID is only its key. In version 1, the layer repeats it as `id`.

Sheet keeps a folder in the version it has, so updating Sheet doesn't change your files. To move a project to version 2:

1. Update Sheet for everyone who opens the project, and wherever `sheet git diff` runs, such as a pull request workflow that builds a pinned commit. An older Sheet can't open version 2. It reports the design and leaves the files alone.
2. Merge open branches that change designs. If a branch from before the upgrade replaced an image, Git can put the new image in the wrong file. Sheet then reports the file and doesn't load it. Restore that file from the upgrade commit and replace the image in Sheet.
3. Run `sheet project upgrade <folder>` and commit the result on its own.

If a design isn't in sync, the command says which one and upgrades nothing.

You can still merge a branch in version 1 after the upgrade, though conflicts are more likely. **Resolve…** reads both versions and writes version 2. After a merge without conflicts, a few files can keep the version 1 form until the next edit, and Sheet reads them as they are. History and **Restore** also read commits in version 1.

## Limits

- A design ID belongs to one folder at a time. Opening a second checkout of the same project, such as a worktree, moves its designs to that checkout. Give parallel agents their own `SHEET_DATA_DIR`.
- Copying a design folder by hand doesn't make a new design, because both copies share an ID. Duplicate it in Sheet.
- Replace images in Sheet, not in `assets/`. In version 2, Sheet reports a file whose contents don't match its name and stops syncing that design until you restore the file. In version 1, Sheet loads the new image, but you may need to reopen the design to see it.
- Sheet reads the images of a checkout that uses Git LFS, but not from commits. In version 2, History, **Restore** and **Resolve…** report the image.

## Agents

Call `context` with `{"op":"listDesigns"}` to list designs with their `project` and `files`. To create a project design, call `design` with `{"op":"createDesign","name":"…","project":"…"}` using your working folder. The folder must already be open in Sheet; agents can't open one.
