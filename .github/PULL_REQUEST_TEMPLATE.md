<!-- What this changes and why, in a sentence or two. Add "Closes #123" if it fixes an issue. -->

**How to test**

<!-- The shortest steps a reviewer can follow. -->

1.

**Screenshots**

<!-- Before and after for anything visible; "Not applicable" otherwise. -->

**Checklist**

- [ ] `cargo test --workspace` passes in `apps/native`, or the change doesn't touch the app
- [ ] For the browser extension, `npm test` passes in `extensions/browser-capture` and the rebuilt `generated` files are committed
