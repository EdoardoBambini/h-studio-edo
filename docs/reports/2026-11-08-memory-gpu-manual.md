# Memoria, telemetria GPU e manuale — 8 novembre 2026

## Problemi affrontati

Il controllo VRAM poteva arrestare l'intero motore per un superamento di soli
4 MiB: il fitting puntava allo stesso margine usato come soglia di emergenza.
I contatori GPU della Home descrivevano soltanto l'adattatore; le valutazioni
del prompt lasciavano righe permanenti e separavano i gruppi di attività.
Il manuale offline veniva presentato come un unico documento continuo.

## Comportamento della memoria

- Il budget operativo di Auto resta sotto la soglia della protezione. Il
  cuscinetto aggiuntivo è il 2% della memoria pertinente, normalmente 64–512 MiB
  e mai oltre un ottavo di un piccolo pool.
- Ogni caricamento a freddo aggiorna il target del solo profilo scaricato usando
  la disponibilità RAM corrente. Il fitting GPU nativo legge la disponibilità
  del device durante il caricamento. Il refresh a freddo non riscrive i parametri
  degli altri modelli già caricati; le transazioni condividono l'esclusione degli
  aggiornamenti catalogo.
- L'ammissione include le allocazioni host note dei profili su GPU dedicata.
  Un'allocazione sconosciuta non diventa una stima inventata.
- Una piccola escursione non critica può rientrare per due secondi. Se persiste,
  viene tentato lo scaricamento di un modello, preferendo quelli inattivi.
  La pressione critica o ancora presente dopo cinque secondi dal primo
  superamento ferma il motore e conserva il blocco dei riavvii automatici.
- Lo scaricamento protettivo può interrompere una generazione; il client riceve
  un errore esplicito. Non vengono ripetuti POST di inferenza, generazioni o tool.
  Resta soltanto il precedente tentativo aggiuntivo limitato dei precaricamenti
  espliciti compatibili con Auto.
- La disattivazione della protezione annulla il recupero ancora in attesa;
  uno scaricamento già inviato non può essere annullato retroattivamente.
- La soglia VRAM riguarda l'uso globale delle schede effettivamente usate dal
  provider, compresi desktop e altre applicazioni. Il limite RAM dei processi
  e la riserva RAM disponibile rimangono controlli distinti. La memoria unificata
  viene conteggiata una sola volta.

Auto non rende caricabile qualsiasi modello: se la sua allocazione minima non
entra, deve fallire chiaramente. Le misure e le stime non sono un limite di
allocazione imposto dal sistema operativo e non riservano fisicamente memoria.
La capacità di residenza, lo scaricamento per inattività e il caricamento su
invio conservano le proprie impostazioni; non è stato imposto Auto-Evict a un
solo modello.

## Telemetria della Home

| Piattaforma | Attribuzione verificabile |
| --- | --- |
| Linux | Contatori DRM `fdinfo`, deduplicati per device/client; VRAM privata residente e attività degli engine nel tempo |
| Windows | Quota dei PID hStudio sullo stesso engine che determina l'utilizzo totale WDDM; campioni invalidi restano sconosciuti |
| macOS | Il footprint Metal resta nella barra della memoria unificata; nessun valore GPU per processo viene inventato |

La VRAM privata Linux è un limite inferiore conservativo: i buffer condivisi
rimangono nella quota non attribuita, per evitare duplicazioni. Su Windows i
contatori di memoria disponibili possono attribuire gli stessi buffer a più
processi: la VRAM resta Total. Le percentuali GPU derivate dagli engine e quelle
globali possono avere intervalli diversi; se non formano una suddivisione valida,
la barra mostra il totale. I tooltip descrivono questi limiti.

## Flusso della chat

`Loading (X%)` è un indicatore temporaneo dell'elaborazione della richiesta
corrente. Può ricomparire dopo un risultato di tool perché la nuova richiesta
include anche cronologia, istruzioni e risultati. Scompare a elaborazione
terminata, non lascia righe completate/interrotte e non divide i gruppi di
reasoning e strumenti. Il caricamento dei pesi continua a usare
`Loading NOMEMODELLO` e `NOMEMODELLO ready`.

Il gateway mantiene incompleti i frame dati SSE fino al loro completamento,
così uno scaricamento protettivo non concatena un errore a metà di un JSON già
trasmesso. Il limite condiviso resta sul singolo evento dati assemblato, non
sull'intera risposta. Commenti e metadati completi possono scorrere senza
accumularsi; terminatori CR/LF, UTF-8 ed EOF compatibili sono gestiti separatamente.

## Manuale e interfaccia

- Overview con quattro percorsi rapidi, schema modello → profilo API → chat e
  accesso ai quattordici argomenti.
- Un argomento alla volta, indice ricercabile anche nel testo completo,
  sottosezioni e collegamenti avanti/indietro.
- Procedure numerate in card, note, tabelle e gerarchia tipografica coerente con
  l'app. Il documento Markdown completo resta la fonte unica e funziona offline.
- Nomi UI selezionati aprono le pagine e i modal esistenti. I collegamenti non
  avviano il provider, installano componenti o modificano impostazioni.
- Ripristino della posizione di lettura nella cronologia e focus preservato
  durante il polling dell'app.
- Eliminato un aggiornamento React sincrono dentro ResizeObserver che poteva
  ridimensionare il modal durante la notifica in WebKit. Fade, clip e thumb già
  presenti vengono riallineati nello stesso frame; il rendering React completa
  la riconciliazione successivamente. Gli errori non vengono soppressi.

Le convenzioni adottate derivano da [Diátaxis](https://diataxis.fr/how-to-guides/)
per i percorsi orientati a un obiettivo, dalle
[procedure Microsoft](https://learn.microsoft.com/en-us/style-guide/procedures-instructions/writing-step-by-step-instructions)
per istruzioni numerate e contestuali, dalle
[indicazioni Google sui collegamenti](https://developers.google.com/style/cross-references)
e dal [primo utilizzo di LM Studio](https://lmstudio.ai/docs/app/basics)
per distinguere download, caricamento e conversazione.

## Verifiche e limiti

Le prove usano dati, porte e processi isolati. Non installano servizi o cambiano
le impostazioni personali. I risultati nativi e grafici sono conservati negli
artefatti locali della verifica, esclusi dalla repository.

| Verifica | Risultato |
| --- | --- |
| TypeScript e suite frontend completa | 358 test, 49 file, tutti passati |
| Test degli script di distribuzione/runtime/aggiornamenti | 63 passati |
| Suite Rust macOS | 652 passati, 26 ignorati dalla suite ordinaria |
| Suite Rust Linux | 635 passati, 27 ignorati dalla suite ordinaria |
| Clippy macOS su libreria e test, warning bloccanti | Passato |
| Moduli GPU Linux/Windows, controlli di tipo e Clippy incrociati | Passati; non equivalgono a prove native Windows |
| Build frontend desktop e chat web | Passate |
| Build binari macOS e Linux | Passate |
| Runtime e Tailscale incorporati su macOS | Manifest e integrità verificati |

### Utilizzo reale del provider

Su **macOS/Metal** e **Linux/Vulkan** il binario headless
aggiornato ha eseguito: avvio senza modelli caricati, caricamenti Auto,
inferenza SSE con avanzamento del prompt, due modelli residenti, scaricamento,
API ancora raggiungibile e Stop seguito immediatamente da Start. Le impronte
delle impostazioni personali risultano identiche prima e dopo.

Su Linux il test con **Qwen 27B**, protezione attiva e contesto/layer Auto ha
confermato che il contesto allocato varia con le risorse disponibili. Entrambe
le generazioni sono terminate senza arresto. La prova ha misurato la VRAM
globale, quella libera e la quota attribuita a hStudio.

Un'ulteriore prova Linux ha impostato deliberatamente un tetto VRAM basso
(1.794 MiB) con un modello piccolo e allocazione fissa: il campionatore reale
ha rilevato lo sforamento, scaricato il modello inattivo e mantenuto online
l'API. La prova non ha esaurito fisicamente la memoria della scheda.

L'audit nativo aggiuntivo, eseguito su entrambi i sistemi con il runtime
incorporato e SmolLM2 reale, ha verificato un aggiornamento catalogo concorrente,
gli argomenti invariati del modello già caricato, una generazione interrotta
con errore `memory_pressure`, l'API ancora online e una richiesta successiva
riuscita senza ereditare l'errore. È passato anche il turno nativo hChat su CPU.

### Utilizzo dell'interfaccia

Le prove Chromium e WebKit coprono light/dark, larghezza 720 px, ricerca nel
manuale, sottosezioni, link alle pagine e ai modal reali dell'app, cronologia,
scroll ripristinato e focus mantenuto durante il polling. L'apertura dei
collegamenti del manuale non ha avviato il provider. L'indicatore Loading è
stato aggiornato e rimosso interattivamente, senza dividere il gruppo di lavoro.

Le prove di regressione dei fade hanno verificato l'allineamento nello stesso
callback di resize (scostamento 0–0,5 px), clip e bordi textarea, livelli di
popup/modal, hover/idle delle scrollbar, trascinamento oltre la finestra e
ancoraggio della chat mobile (scostamento massimo osservato 0,016 px).

Queste prove grafiche usano i componenti effettivi con fixture isolate; non
vengono presentate come una verifica nativa completa di ogni schermata sui tre
sistemi operativi. Non era disponibile una macchina Windows per prove native:
la copertura Windows aggiuntiva riguarda i moduli GPU e i controlli statici.

### Regressioni intercettate durante lo sviluppo

- Un riferimento forte al listener API nel callback di recupero impediva il
  riavvio immediato sulla stessa porta: rimosso e verificato con unit test e
  Stop/Start reali su entrambi i sistemi.
- Un'interruzione di un modello poteva essere attribuita a una richiesta ancora
  in coda: la correlazione usa adesso un'epoca monotona registrata all'inoltro.
  Gli stream sani senza alias risolvibile non vengono interrotti per lo
  scaricamento di un altro modello.
- Un errore SSE poteva essere concatenato a metà JSON: introdotto il framing
  completo, con test di frammentazione, limiti, UTF-8 e terminatori.
- La protezione Off poteva mantenere vecchi target locali di fitting: eliminati.
  Le attese di caricamento non mantengono una policy RAM obsoleta.
- GPU con nomi uguali o device Metal riordinati potevano produrre associazioni
  ambigue: identità persistenti e corrispondenze fisiche univoche precedono i
  nomi; non viene scelto arbitrariamente il primo device.
- Rientrare nel manuale da Settings poteva perdere lo scroll; aprire il pannello
  provider da quel percorso poteva innescare un errore ResizeObserver in WebKit.
  Entrambi i flussi sono stati corretti e riprovati.

Gli artefatti locali principali sono `artifacts/memory-manual-qa/`,
`artifacts/manual-*-overview.png` e `artifacts/manual-*-procedure.png`.
La copia Linux usata per i test risiede in una cache separata dal sorgente
personale; quattordici file backend pertinenti sono stati confrontati tramite
SHA-256 e coincidono con questa revisione locale.
