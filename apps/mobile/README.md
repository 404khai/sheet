# Sheet mobile preview

This is the [Blood Native](https://github.com/erkamyaman/blood-native) player Sheet includes in Expo projects. Run it here to try the sample. In an export, `src/design.blood` contains data for the selected design and `assets/` holds its artwork. The project is self-contained after installation. It has no connection to the Sheet library or MCP server.

## Try it on a phone

1. Install Node 22.13 or newer, [Blood 0.0.23](https://blood-lang.org), and LLVM with clang and wasm-ld on your computer. On macOS, `brew install llvm lld` supplies both tools. On Linux, put the LLVM bin directory containing both programs on PATH.
2. Run `npm ci`, then `npm run doctor`. The checks for Xcode and the Android NDK only matter when making your own device builds.
3. Run `npm test`, then `npm start`. Scan the QR code in a compatible Expo Go on the same Wi-Fi network. For a physical iPhone, sign in to Expo Go and the Expo CLI with the same account. See [Expo’s setup instructions](https://docs.expo.dev/get-started/start-developing/).
4. To use a development build, run `npx expo run:ios` on a Mac with Xcode, or `npx expo run:android` with the Android SDK, NDK and JDK installed.

The device supplies its status bar, keyboard, gestures and safe areas. On iOS 26 or later, glass uses [Expo GlassEffect](https://docs.expo.dev/versions/latest/sdk/glass-effect/). Earlier iOS versions use a blur. Other platforms use a translucent tint. Browser preview cannot display native platform views.

## Edit the preview

- `src/main.blood` draws native views, fields, switches, scroll containers, screens and sheets.
- `src/model.blood` handles events and keeps the preview’s temporary state.
- `src/design.blood` holds the frames, paint order, input defaults and links.
- `src/main_tests.blood` opens the preview using Blood Native’s iOS and Android test environments.

Edits here stay in this project. To update a preview from Sheet, export a fresh copy. See the included export notes for any approximations.
