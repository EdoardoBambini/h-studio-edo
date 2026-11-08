# Audit funzionale — 8 novembre 2026

## Ambito e metodo

Questo controllo verifica l'uso delle funzioni dell'app attraverso l'interfaccia,
oltre alle suite automatiche. Il lavoro su runtime, Auto fit, residenza e pannello
è descritto nel [report di implementazione](2026-11-08-auto-fit-provider-controls.md).
La versione resta 0.2.4. Nessun push, nuova release o avvio di GitHub Actions.

Le prove sono distinte per superficie e backend:

- **macOS nativo:** app Tauri completa, con identificatore e dati di audit
  separati, controllata attraverso l'accessibilità di AppKit. Comandi, dialoghi,
  download, impostazioni e inferenza hanno usato il backend effettivo.
- **Linux nativo:** app Tauri/WebKitGTK effettiva, controllata attraverso
  AT-SPI, con dati e identificatore separati. Sono state lette anche le risposte
  del provider per verificare l'effetto dei comandi.
- **hChat ed Extensions:** controlli React correnti in Chrome su Mac, collegati
  alternativamente a un owner nativo macOS o Linux. Conversazioni, file,
  installazioni, MCP e inferenza erano reali. Il selettore di cartella di questo
  audit restituiva un percorso isolato; questa sostituzione non prova il dialogo
  nativo. Gli eventi provenivano dall'owner effettivo tramite relay.
- **Chat condivisa:** browser collegato al server reale del Mac, con pairing e
  cookie effettivi. Nessuna risposta API intercettata o sostituita.
- **Fixture grafiche:** Chromium/WebKit, chiaro/scuro e desktop/mobile, usati
  separatamente per layout, progressi e fade. Non vengono contati come uso del
  backend nativo.

Le verifiche del 4 e 6 novembre rimangono evidenze storiche. Non sostituiscono le
prove attuali. Anche il successo di un flusso non certifica tutte le sue varianti
di sistema operativo, hardware, rete e impostazioni.

## Uso dell'app nativa

| Area | macOS | Linux |
| --- | --- | --- |
| Pagine e impostazioni | Creazione e modifica di profili con persistenza; salvataggio Light, context Auto e GPU layers Auto; apertura della conferma per modifiche non salvate e ritorno alla pagina | Navigazione nelle otto pagine; Start page salvata; Light/Dark salvati; Discard delle modifiche; Memory protection On/Off persistiti; Auto/All/Custom nei layer e ripristino con Discard |
| File chooser | Dialogo OS Browse aperto, selezione ricevuta e cartella download precedente ripristinata | Dialogo GTK per la cartella modelli aperto; Cancel torna all'app |
| Modelli e download | Ricerca Hugging Face e file della repository; Q5 scaricato; rimozione della cronologia conserva il modello; F16 messo in pausa, ripreso nella stessa card e rimosso con pulizia del parziale; eliminazione definitiva Q5 verificata sul filesystem e file nuovamente selezionabile nello store | Profilo creato scegliendo un modello; duplicazione, esposizione e rimozione verificate nell'interfaccia; switch Model default del sampling blocca e sblocca i campi |
| Provider | Start, Load e Unload dal pannello; impostazioni Auto usate dall'inferenza reale; selezionare un modello dormiente non lo carica, Send lo riattiva e produce la risposta | Start/Stop a catalogo vuoto con `/health` e `/v1/models` reali; Tiny caricato dalla UI, quattro token prodotti; Cancel della conferma Stop conserva il modello pronto; conferma Stop chiude l'endpoint; nuovo Start, Load, Unload e Stop riusciti |
| Connessione LAN | Abilitazione, chiave nominativa e copia negli appunti OS; richiesta reale con due token su Metal; rotazione: vecchia chiave 401, nuova 200; eliminazione: 401; disabilitazione LAN | Gateway autenticato verificato separatamente nel core; non viene dichiarata una nuova prova completa della configurazione LAN dalla UI Linux |
| Stato e chiusura | Home/Activity visitate durante il lavoro; Stop e Quit con controllo della scomparsa di PID e porte dell'audit | Chiusura della finestra con comportamento predefinito ed exit 0; callback Start/Stop del tray provate con watcher isolato, con il limite indicato sotto |

I selettori Vulkan On, Off e Auto sono stati salvati dalla UI Linux per la
GPU di prova, poi la selezione CPU è stata ripristinata. Questo prova selettore e
persistenza; non viene presentato come una nuova generazione GPU in ciascuna
delle tre modalità. Il confronto nativo Auto/On/Off del modulo resta un'evidenza
separata.

Per il download F16 la pulizia ha rimosso il contenuto parziale. Il file di lock
vuoto, usato per coordinare la proprietà del download, è stato conservato
intenzionalmente. Rimuovere una voce completata dalla cronologia ha invece
lasciato il GGUF scaricato al suo posto.

Evidenze: `artifacts/current-native-ui-actions-mac.jsonl`,
`artifacts/current-native-api-profiles-mac.png`,
`artifacts/current-native-chat-transcript-mac.json`. Per Linux,
`artifacts/linux-ui-20261108/LINUX_NATIVE_COVERAGE.md` raccoglie le azioni e i
limiti; `native-gtk-actions.json`, `native-gtk-focused.json` e
`native-tiny-run78927.stdout.txt` conservano le prove puntuali nella stessa
cartella. La matrice dettagliata di 98 gruppi di azioni è in
`artifacts/current-functional-ui-coverage-20261108.json` e nella sua versione
Markdown; distingue i sottoinsiemi provati dai casi ancora non verificati.

## hChat, skill, plugin e permessi

Sono riusciti **16 flussi UI con backend macOS** e **16 con backend Linux**.
La UI di questo gruppo era renderizzata in Chrome su Mac: non sono 16 prove
aggiuntive nel WebKitGTK di Linux. Il modello usato era Qwen 27B con DFlash2
effettivo; MCP e operazioni sui file non erano risposte simulate.

I flussi comprendono:

1. Aggiunta manuale di un MCP HTTP, handshake, strumenti rilevati e
   disabilitazione/riabilitazione.
2. Importazione manuale di una skill, disabilitazione/riabilitazione e uso reale
   dalla chat attraverso selettore del modello, composer e Send.
3. Ricerca degli strumenti del plugin e chiamata MCP dopo Allow once, con valore
   restituito dal server effettivo.
4. Create Skill: nuova bozza, scrittura e lettura dei file da parte del modello,
   revisione e importazione confermata nell'interfaccia.
5. Create Plugin: package e marketplace creati dal modello, aggiunta della
   sorgente, installazione revisionata e uso della skill inclusa con una chiamata
   al relativo MCP. La verifica segue gli ID delle connessioni del package,
   senza assumere che il nome del plugin coincida con quello della connessione.
6. Aggiunta di un modello esterno con metadati dell'ID esatto, modifica che
   conserva la chiave salvata e rimozione della connessione.
7. Stop dell'output con interruzione neutra nel flusso; errore HTTP 400 per un
   modello inesistente mostrato nella conversazione.
8. Rinomina e cancellazione definitiva della chat dal menu contestuale;
   apertura plugin → skill inclusa → Back mantenendo la pagina Plugins.
9. Riordino, disabilitazione e rimozione di un marketplace senza eliminare il
   package già installato.
10. Conferma Full access e lettura/scrittura esterna senza richieste; ritorno ad
    Ask, lettura libera ed edit esterno con una richiesta di approvazione.

Separatamente, i due owner nativi hanno superato **quattro workflow finali per
sistema**: creazione del plugin tramite modello, installazione/skill/MCP,
compattazione reale con contesto 4k e token, riavvio con persistenza di chat e
selezione del modello e cancellazione definitiva. Le prove native più ampie
hanno usato anche lettura, scrittura, edit, terminale, approvazioni internet e
cancellazione.

Evidenze UI: `fresh-hchat-ui-mac-final-20261108.json`,
`fresh-hchat-ui-extra-mac-20261108.json`,
`fresh-hchat-ui-permissions-mac-20261108.json`,
`fresh-hchat-ui-linux-final-20261108.json` e
`fresh-hchat-ui-extra-linux-20261108.json`, tutti in `artifacts/`.
Le prove native finali sono `fresh-hchat-native-mac-final-20261108.json` e
`fresh-hchat-native-linux-final-20261108.json`. Il riepilogo è
`fresh-hchat-audit-summary-20261108.json`.

## Chat condivisa

Dall'app nativa Mac è stata abilitata Chat sharing e generato il pairing per
un browser reale. La selezione del modello e l'invio hanno prodotto una risposta
effettiva; il reload ha ritrovato il messaggio salvato. La revoca ha impedito il
successivo accesso del client. Sono state controllate viste desktop e mobile,
senza intercettare le risposte del server.

Il controllo spento mostra ora **Enable chat sharing**, verificato anche nella
finestra nativa. L'abilitazione e la disabilitazione sono state usate realmente.
Le viste mobile non sostituiscono un iPhone fisico con tastiera e chrome del
browser: quel comportamento non viene certificato da queste prove.

Evidenze: `artifacts/current-remote-native-ui-result.json`,
`artifacts/current-remote-native-ui-ready.json`,
`artifacts/current-native-remote-dialog-wording-mac.json` e screenshot
`current-real-remote-chat-{mobile,desktop}-mac.png`.

## Problemi trovati e correzioni

### Compattazione con provider hStudio esterno

La generazione del checkpoint disabilitava il thinking solo per il modello
interno. Un hStudio esterno riconosciuto continuava a ragionare, consumando
l'output disponibile al riassunto. Inoltre un checkpoint troppo verboso poteva
terminare per lunghezza, pur avendo già creato i file richiesti.

Ora il flag del template viene usato anche per hStudio verificati con supporto
input-token; non viene aggiunto agli altri provider. Il prompt del checkpoint
ha un obiettivo di parole proporzionato al budget di token. Un risultato fermato
per lunghezza consente un solo nuovo tentativo del riassunto, senza strumenti,
con un obiettivo più breve e lo stesso budget. Non ripete il task né le azioni
dei tool. Entrambi i tentativi contribuiscono all'uso riportato. Se anche il
secondo fallisce, restano checkpoint precedente e cronologia completa.

I workflow finali di creazione plugin e compattazione sono stati ripetuti con
successo su entrambi i backend; le esecuzioni fallite precedenti sono conservate.

### Tre gate di lifecycle obsoleti

I test opt-in macOS user-launchd, macOS system-service e Linux systemd
presumevano che Stop dell'inferenza terminasse l'owner. Questa aspettativa era
incompatibile con il mantenimento della chat e dei modelli esterni.

I tre script ora separano le verifiche: `stop_runner` rende l'inferenza inattiva
con lo stesso owner/PID; `shutdown_owner` termina l'owner. La prova reale
user-launchd su Mac ha verificato anche attivazione, attivazione ridondante,
assenza di riavvio dopo uscita esplicita e recupero da crash. Gli altri due gate
privilegiati sono stati controllati sintatticamente; non viene dichiarata una
nuova installazione di sistema o esecuzione CI.

### Correzioni del driver di audit

Un pulsante Done era già stato rimosso quando il driver tentava di premerlo, e
un controllo assumeva che plugin e connessione MCP avessero lo stesso nome.
Queste aspettative sono state corrette nei driver senza modificare il prodotto.
Anche un tentativo anticipato di Load durante Starting è stato ripetuto
aspettando lo stato utilizzabile.

Dopo una risposta HTTP 429 del provider è stato usato Qwen reale
come alternativa. Un errore CODESIGN durante il test Mac derivava invece dalla
compilazione parallela che sovrascriveva il runtime debug in esecuzione. Le
risorse originali erano valide; il runtime ricreato su un nuovo inode ha
generato correttamente con Auto/Metal. Non viene conteggiato come bug di prodotto.

## Limiti e pulizia

Non sono stati provati un nuovo installer su Windows, tutti i driver/device,
un riavvio fisico prima del login, installazione/login Tailscale e tunnel SSH
completi fra due dispositivi, un aggiornamento firmato installato, generazione
immagini con un account reale o un OOM incontrollato. Le verifiche di gateway,
protocollo, firma e provisioning restano separate dall'uso dei rispettivi flussi
OS. I valori numerici custom di alcuni controlli GTK non sono stati inseriti
tramite l'interfaccia di accessibilità disponibile.

La finestra Mac di audit aveva un'identità e una configurazione chrome proprie;
non certifica i traffic light, bordi e ombre della build distribuita. Su Linux
le callback tray hanno funzionato con un watcher isolato, ma la visibilità del
nuovo elemento nel tray GNOME della sessione normale non è stata confermata.

Gli owner, MCP, dati e forward privati dei test hChat sono stati rimossi e le
relative porte controllate chiuse. Anche l'app nativa Mac di audit è stata
chiusa e i suoi file temporanei rimossi. Il test Linux ha preservato
i processi e le impostazioni preesistenti. L'isolamento D-Bus del test
Linux ha richiesto il ripristino del socket di accessibilità. Bus, registry e
nuovi client GTK sono stati verificati funzionanti; l'impostazione GNOME è stata
riportata al valore originale. Non era stato
acquisito un inventario AX della vecchia finestra prima del test: l'assenza di un
suo export dopo l'audit non dimostra una regressione.

Le suite automatiche e le prove funzionali vengono registrate separatamente in
[VALIDATION](../VALIDATION.md). L'ultimo controllo Mac ha superato 622 test nativi
con 25 opt-in esclusi, 349 test frontend e 63 test degli script, oltre a
TypeScript, Clippy senza warning, build e verifica dei runtime. La nuova build
Mac comprende anche la documentazione aggiornata incorporata nelle skill.
Su Linux l'ultimo run ha superato 605 test nativi con 26 opt-in esclusi, Clippy
su tutti i target con warning negati, TypeScript, 349 test frontend, 63 test
degli script, build frontend e verifiche dei runtime. La build nativa finale,
eseguita dopo quella frontend senza configurazione di audit, è riuscita;
l'identificatore normale è presente e quello dell'audit assente.

I log Mac sono `artifacts/current-functional-final-native-mac.log`,
`current-functional-final-clippy-mac.log` e
`current-functional-final-native-build.log`. Per Linux, nella cartella
`artifacts/linux-ui-20261108/`, i log finali sono `final-native-tests.log`,
`final-clippy-all-targets.log` e `final-post-frontend-build.log`; identità del
binario e pulizia sono registrate in `final-normal-binary.json` e
`final-native-cleanup.json`.
