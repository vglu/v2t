How the README screenshots are made (card 218)
===============================================

They are real captures of the current interface, taken by the ui-shots
harness (the same React app, real CSS and i18n, Tauri backend mocked).
They are NOT hand-drawn prototypes and NOT shots of the packaged app.

Reproduce:

    npm run shots -- frame record-tabs-text summary-ready

Output lands in .scratch/screens/<frame>/<frame>--<lang>--<skin>--<WxH>.png
(.scratch is gitignored). Copy these five into docs/screenshots/:

    frame/frame--en--light-paper--1280x800.png            -> start.png
    record-tabs-text/record-tabs-text--en--light-paper--800x600.png -> record-text-light.png
    record-tabs-text/record-tabs-text--en--dark-studio--800x600.png -> record-text-dark.png
    summary-ready/summary-ready--en--light-paper--800x600.png       -> summary-light.png
    summary-ready/summary-ready--en--dark-studio--800x600.png       -> summary-dark.png

Frames are defined in ui-shots/screens.ts; the lang/theme/skin/size axes
come from ui-shots/matrix.ts. "frame" is the only frame rendered at
1280x800 (wide hero); the record and summary frames are 800x600.

When the interface changes, re-run the command above and re-copy.
