# White Dragon Pet

Download the [latest release](https://github.com/Mao-maocoder/GPT_pet/releases/latest). On Windows x64, extract the ZIP and run the executable. On macOS 12 or newer, open the universal DMG and drag the app to Applications. The Windows app is unsigned. The Mac app uses an ad hoc signature and has not been notarized.

Right-click the dragon to open the menu. Move the pointer away to close it. The language and Codex settings panels stay open until you go back or dismiss them. Drag the dragon to move her. Use the system tray or menu bar to bring her back or quit.

## Change the language

Click the globe near the top of the menu. Choose a language by its native name or choose **Use system language**. The change applies immediately and persists after restart. When no supported preference matches, the app uses English.

The pet works without Codex. For optional plugin integration, install Node.js 18 or newer, then open **Codex → Install Codex plugin** in the pet menu. Review the six hooks in Codex Settings and start a new chat. The plugin sends event types and task and tool call IDs to the pet on the same computer. It does not send conversation text or make approval decisions.

## Add a translation without rebuilding

1. Save [en.json](https://raw.githubusercontent.com/Mao-maocoder/GPT_pet/main/src/locales/en.json) as a UTF-8 JSON file. Change `locale` to a language tag such as `it-IT` and `name` to the native language name.
2. Translate the values. Keep keys and placeholders such as `{time}`, `{pct}` and `{period}`. You can reorder placeholders. Omit untranslated keys to use English.
3. Right-click the dragon, click the globe, then choose **Import translation (.json)**. Only import translations you trust. The file is processed locally and must be at most 128 KiB. Importing another translation replaces the saved custom pack.
4. Test the menus, approval preview, quota bubble and tray menu. Use the globe to switch back. Messages supplied by external tools stay in their original language.

A short Italian pack is enough to try it.

```json
{
  "locale": "it-IT",
  "name": "Italiano",
  "language": "Lingua",
  "auto": "Usa la lingua di sistema",
  "back": "Indietro",
  "quota": "Controlla i limiti GPT",
  "remaining": "{period} · resta {pct}",
  "resets": "Ripristino {time}",
  "quit": "Esci"
}
```

To contribute a built-in language, add your complete JSON file under `src/locales/`, register it in `src/i18n.ts` and add the language tag to `src-tauri/Info.plist`. Please keep labels short enough for the 340 × 430 window.
