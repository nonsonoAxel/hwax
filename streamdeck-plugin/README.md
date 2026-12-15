# HWAX Stream Deck plugin

Plugin Stream Deck (SDK v3, Node 24) che mostra i sensori del daemon HWAX (`ws://127.0.0.1:17321/ws`) sui tasti.

## Comandi

    npm install
    npm run typecheck
    npm run build        # rollup -> com.hwax.monitor.sdPlugin/bin/plugin.js
    npm run validate
    npm test
    node scripts/live-test.ts <cartella-output>   # richiede il daemon in esecuzione

## Installazione in Stream Deck

    npx streamdeck link com.hwax.monitor.sdPlugin      # sviluppo
    npx streamdeck restart com.hwax.monitor
    npx streamdeck pack com.hwax.monitor.sdPlugin      # crea il .streamDeckPlugin

Le etichette personalizzate sono lette (sola lettura) da `%APPDATA%\HWAX\labels.json`.
`scripts/gen-icon.ts` rigenera le icone PNG del marketplace.
