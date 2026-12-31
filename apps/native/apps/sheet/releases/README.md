# What’s New

The desktop embeds the file matching the workspace version, so an offline launch shows the notes for the installed version. A missing file during development hides the dialog. The app remembers displayed versions in local settings. Settings → About → What’s new opens it again.

## With each change

Always update [unreleased.json](unreleased.json) alongside a user-visible change. Group related improvements into one entry, keep the wording specific and remove entries for reverted work. During release preparation, update the candidate’s versioned file for changes shipping in that release. Leave published versions alone.

## Before tagging a release

1. Review the changes since the last tag. Move the entries that will ship from `unreleased.json` into `X.Y.Z.json` using the exact Cargo version without a leading `v`. Reset the queue to `[]` or keep deferred entries for the next release. See [1.8.0.json](1.8.0.json) for the format.
2. Edit for clarity. Each uses a symbol name from [icons.rs](../src/icons.rs), a title and one sentence describing what someone can do. Put the most useful change first. Keep engineering details in the GitHub release.
3. Add each English title and detail as a key in the [four interface catalogs](../i18n/app). The build checks the English keys. The language tests check all catalogs.
4. Preview both themes using a disposable library. Confirm the last entry and footer are reachable at the smallest supported window.

Run from `apps/native` with a debug build.

```sh
cargo build -p sheet
library=$(mktemp -d)
SHEET_DATA_DIR="$library" target/debug/sheet --snap "$library/day.png" --scene whats-new --settle --size 1200x812
SHEET_DATA_DIR="$library" target/debug/sheet --snap "$library/night.png" --scene whats-new-dark --settle --size 960x620
cargo test -p sheet --lib whats_new
```

## Reusable release-writing prompt

> Prepare Sheet’s in-app What’s New for the version in the native workspace manifest. Compare unreleased.json and the release candidate with the previous published tag. Move only verified changes into the release and keep any deferred entries in unreleased.json. Verify each feature in the shipping code, excluding reverts, open PRs, and internal work. Write the matching versioned JSON in this directory. Lead with the change users will notice first. Give each highlight a relevant Sheet icon, a brief concrete title and one sentence describing an action or improvement. Group related fixes, avoid marketing claims and keep the list easy to scan. Update all four language catalogs, render both appearance settings, check a compact window and run the release dialog tests. Report any uncertainty. Leave tags and publishing to the maintainer.
