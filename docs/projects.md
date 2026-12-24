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
      assets/           images the design uses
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

## Limits

- A design ID belongs to one folder at a time. Opening a second checkout of the same project, such as a worktree, moves its designs to that checkout. Give parallel agents their own `SHEET_DATA_DIR`.
- Copying a design folder by hand doesn't make a new design, because both copies share an ID. Duplicate it in Sheet.
- An image replaced under the same file name may need the design reopened to show.

## Agents

`listDesigns` returns each design's `project` and `files`. Pass your working folder as `project` to `createDesign`. The folder must already be open in Sheet; agents can't open one.
