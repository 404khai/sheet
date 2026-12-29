# Expo project from Sheet

In this folder, run `npm install`, then `npm start`. Open the project in Expo Go on a compatible iPhone, iPad or Android device. See [running an Expo app](https://docs.expo.dev/get-started/start-developing/) for simulator and device setup. Run `npm run typecheck` to check your changes.

Edit the screen components and their React Native styles in `App.tsx`. The app scales each screen to the available width, allows vertical scrolling and accounts for device safe areas. A page with several screens opens with a screen picker. A single frame opens directly.

- The styles use measured positions in the original frame. Review text wrapping with the device fonts. Add any custom fonts and responsive layout rules your app needs.
- Local pictures and vector artwork are PNG files in `assets/` when present. Check `export-notes.json` for warnings about missing images and approximations.
- Native controls and supported prototype actions run locally. Connect your own application data and handlers before shipping.

This is a one-way export. It runs independently of Sheet. Save your changes before replacing these files with another export.
