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

Le etichette personalizzate e la lingua (campo `lang`) sono lette (sola lettura) da `%APPDATA%\HWAX\labels.json` e `ui.json`; con lingua "auto" vale quella di Windows, perché l'app Stream Deck non ha l'italiano.
`scripts/gen-icon.ts` rigenera le icone PNG del marketplace.

## Stream Deck+ e soglie

La stessa azione "Sensor Display" funziona anche su manopola/touch strip (Stream Deck+): la rotazione passa al sensore precedente/successivo (stesso ordine del menu del Property Inspector, i sensori sono salvati nelle impostazioni), pressione della manopola o tocco sulla strip cambiano modalità (testo → barra → grafico). Etichetta, soglie e colore restano invariati ruotando.

Soglie opzionali "Avviso sopra" / "Critico sopra" (vuoto = spento), nell'unità grezza del sensore (%, °C, MHz, MB…, non quella formattata): valore ≥ avviso → ambra `#FFB020`, ≥ critico → rosso `#FF4D4F` (colore di testo/barra/grafico).
