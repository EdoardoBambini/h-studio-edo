# Completamento del provider — 6 novembre 2026

## Ambito

Implementazione dei dieci miglioramenti concordati dopo il confronto con Ollama
e LM Studio, seguita da controlli incrociati e verifiche su macOS e Linux.
Il lavoro non aggiorna l'app installata e non produce una release.
Le modifiche a plugin e provider già presenti nella copia di sviluppo sono
state conservate.

**Non sono state cambiate le politiche di protezione della memoria:** riserve,
limiti, switch, campionamento e arresto del provider mantengono il comportamento
precedente. Anche ranking dei backend, numero di modelli residenti, caricamento
solo su richiesta e timeout di inattività restano quelli scelti dall'utente.

## I dieci punti

| Punto | Implementazione | Verifica e limiti |
| --- | --- | --- |
| 1. Identità GPU | La selezione salva l'identità fisica disponibile oltre all'indice del runtime. Il PCI correla lo stesso adattatore fra backend, ma la scelta resta specifica del backend. Prima dell'avvio e delle modifiche del catalogo, l'identità viene risolta nell'indice attuale. | Riordinamento, identità mancante e corrispondenze ambigue coperti da test. Vulkan ha restituito l'indirizzo PCI della GPU di prova. UUID assenti non vengono inventati; una GPU Apple Silicon integrata e univoca usa una chiave logica confermata dall'OS, non un presunto UUID. |
| 2. Verifica del backend | Un GGUF sintetico deterministico di circa 40 KiB inizializza il vero engine in un processo isolato. Verifica device selezionato, offload, quattro token di input, due generati e probabilità numeriche attese. | Prova reale con Metal e Vulkan. Un timeout, device occupato o memoria temporaneamente insufficiente resta inconclusivo. La prova non certifica tutti i kernel di tutti i modelli. |
| 3. Peso dei tensori | Gli header forniscono il totale esatto dei byte codificati dei tipi GGML supportati, più componenti input/output/layer e allocazione singola maggiore. Dimensione su disco e memoria stimata rimangono distinte. | Quantizzazioni con overhead di blocco, overflow, directory incomplete e shard con metadati solo nel primo file coperti. Repacking, allineamento e staging del backend non sono misurati da questo totale. |
| 4. Cache e stato | Stime estese a layout SWA supportati, MLA compressa con metadati espliciti, dimensioni per layer, shared-KV e stato ricorrente ibrido. Padding e maschere seguono il runtime fissato dal progetto. | Layout non determinabili rimangono incompleti. Stato mancante non viene sostituito con zero. I test confrontano maschere, padding, layer senza cache e geometrie diverse. |
| 5. Configurazione effettiva | Store e anteprima del profilo usano backend/device selezionato, contesto effettivo, offload, Flash Attention e batch reali. Un draft ordinario ha cache e allowance proprie; projector e metodi con sharing non determinabile mantengono i limiti espliciti. | Non vengono caricati modelli per mostrare l'anteprima. Working buffer e allocatore restano una stima prudente, non un conteggio esatto dello scratch del driver. Zero GPU layers non viene confuso con il device CPU-only. |
| 6. Indicazioni Metal | Letti `recommendedMaxWorkingSetSize` e `maxBufferLength`. Il primo avvisa sul working set raccomandato; il secondo controlla la maggiore allocazione nota. | La guida raccomandata non viene usata come capacità fisica, limite di protezione o garanzia di allocazione. Memoria unificata conteggiata una sola volta. Test nativo sul Mac. |
| 7. Offload parziale | Somma dei byte reali dei layer selezionati e dell'output secondo gli indici del loader, anziché una frazione uniforme del file. Input, output condiviso e MTP inattivo hanno regole separate. | RAM e VRAM dedicate confrontate separatamente. Auto, allocazioni multi-GPU e pool ausiliari non risolti non diventano un fit positivo. |
| 8. Split GGUF | Un solo elemento della coda coordina tutti gli shard consecutivi della stessa revisione immutabile, con hash e dimensioni di ciascuno. Pausa/ripresa/riapertura conservano stato e progresso. | Staging escluso dalle scansioni; pubblicazione atomica esclusiva dell'intero gruppo verificato. Test reali su tre shard ufficiali, oltre a fixture di interruzione, conflitti, link e pulizia. Nessuna sovrascrittura di modelli esistenti. |
| 9. LAN IPv6 | Listener e URL supportano IPv6 privato ULA oltre a IPv4 privato, con parentesi nell'URL e verifica dell'interfaccia assegnata. | Autenticazione, revoca e streaming verificati su loopback IPv4/IPv6. `::` non apre un listener wildcard. HTTP pubblico, overlay Tailscale in LAN e link-local con scope non vengono abilitati. |
| 10. Preflight e diagnostica | Validazione dei byte/payload, geometrie note, offset nativi, nomi duplicati, overflow e quantizzazioni rimosse prima del caricamento. I fallimenti generici ricevono un ID diagnostico e una causa stabile solo se attribuibile al tentativo corrente. | Risposte HTTP e campi upstream preservati. Nessun retry automatico, nessun log grezzo o percorso privato esposto. I casi ambigui rimandano all'evento correlato in Activity, senza inventare la causa. |

## Correzioni emerse durante il double-check

- Gli shard successivi di uno split standard possono omettere architettura e
  altri metadati del modello: il primo shard resta autorevole e le directory
  dei tensori successive contribuiscono al totale.
- L'anteprima applica lo stesso limite del contesto ereditato usato dal preset;
  gli override espliciti restano intenzionali.
- Primary e draft vengono confrontati dopo la risoluzione delle identità
  fisiche. Due vecchi indici uguali non stabiliscono che usino la stessa GPU.
- La topologia di un'altra GPU non viene riutilizzata per una selezione
  sconosciuta o multi-GPU; il default implicito Flash Attention di DFlash
  coincide con quello del preset.
- Il runtime può accelerare operazioni anche con zero layer di pesi sulla GPU:
  in quel caso la VRAM delle operazioni resta incerta. Il vero device CPU-only
  mantiene la normale stima RAM.
- Il parser non rifiuta i tensori vuoti o senza dimensioni che il loader
  fissato dal progetto considera validi. Restano controllati overflow,
  dimensioni negative e blocchi di quantizzazione incompatibili.
- I processi della sonda vengono fermati e raccolti alla cancellazione. Il
  protocollo stdin/EOF del runtime ne lega la vita al processo proprietario;
  su Linux si aggiunge il parent-death signal durante l'inizializzazione.
- Il test di cancellazione attende l'effettivo avvio del processo e del file
  sintetico, evitando un'attesa temporale fragile che il primo run completo
  aveva individuato.
- La correlazione dei fallimenti considera anche stderr tardivo dei tentativi
  precedenti: non assegna la causa di un retry alla risposta di una richiesta
  ancora collegata al tentativo vecchio. Il riuso sequenziale di una porta non
  rende ambigua una richiesta che si unisce a un child già noto.
- La suite Linux ha riprodotto una race preesistente nell'arresto della chat
  condivisa: `abort()` del task non garantiva che il listener fosse già chiuso
  quando lo switch tornava spento. L'arresto ora attende il completamento dei
  task cancellati, prima del ritorno o del nuovo bind; il test usa guardie Drop
  e rebind immediato, senza sleep aggiunti per nascondere la race.
- Un ulteriore errore di Stop/Start ha portato a riprodurre il blocco Unix
  dovuto a connessioni HTTP in `TIME_WAIT`, anche senza listener attivo. API,
  LAN e tunnel usano ora la stessa opzione pre-bind già adottata da Tokio su
  Unix. Non viene usato `SO_REUSEPORT`; Windows conserva il binding precedente.
  Su macOS, dove `SO_REUSEADDR` permette sovrapposizioni fra wildcard e indirizzi
  specifici, un controllo conservativo rifiuta listener wildcard già attivi.
  Questa verifica non promette esclusività kernel contro un altro processo
  che apra una wildcard nel microintervallo fra controllo e bind. Test con
  FIN server-first, cicli HTTP/Stop/Start e wildcard IPv4/IPv6 sono passati.
- L'ispezione di un gruppo remoto ha un budget totale di 32 MiB e 60 secondi,
  anche con molti shard; il limite non si moltiplica per il numero di file.

## Matrice funzionale

| Area | Verifica eseguita |
| --- | --- |
| Provider e catalogo | Avvio/arresto reale, catalogo vuoto, esposizione del primo profilo senza caricamento anticipato, modifiche del catalogo e metadati API. |
| Inferenza | Risposta e usage reali con il piccolo modello SmolLM2 su CPU e GPU, con 31/31 layer offloaded su Metal e Vulkan; valutazione/decoding sintetico sui due acceleratori disponibili. |
| Inattività | Generazione non-streaming più lunga del timeout, polling Home che non prolunga il caricamento, rilascio e riattivazione alla richiesta successiva. |
| Modifiche mentre online | Profili e file estranei, modello idle, richieste attive, caricamento/scaricamento, guardia del catalogo, rollback e rimozione file mappati. |
| Headless / prima del desktop | Binario reale senza display, canale di controllo, stop/start sullo stesso owner e cambio di profili. Nessuna installazione privilegiata o nuovo riavvio fisico in questo controllo. |
| API e connessioni | Gateway reale LAN/SSH, chiavi/autenticazione/revoca, SSE, allowlist dei percorsi, origine browser e loopback IPv4/IPv6. |
| hChat | Turno reale CPU con testo e usage; su Mac e Linux, OpenRouter ha caricato una skill, letto un file del progetto, scoperto/chiamato un vero MCP locale con approvazione e scritto il risultato, con risposta finale corretta e usage riportato per ogni richiesta. Protocolli di errore, token, compattazione, cancellazione e provider esterni nella suite nativa. UI: selezione/reasoning senza attivazione, invio remoto con provider spento e blocco dell'invio locale fino a provider pronto. |
| Skill e plugin | Cataloghi reali, installazioni portabili reali, pacchetto Cloudflare, metadati/icone, enable/disable, licenze, server MCP con Node privato e chiamata `read_graph`, ricerca nel Registry e accesso web/Exa. Eseguiti su entrambe le macchine. |
| Download | Coda e ripresa, range/hash, gruppi completi, rimozione/pulizia, mancata sovrascrittura, presenza locale e riapertura. UI: progresso, pausa, errori, X finale, popup e scrollbar, temi chiaro/scuro. |
| Navigazione e impostazioni | Otto pagine principali, cinque tab del profilo, anteprima memoria, tema/annullamento, skill aperta da plugin e ritorno, sidebar, ricerca divisa per installati/disponibili, installazione/disinstallazione e shortcut Create Plugin. |
| Packaging e aggiornamenti | Manifest del runtime e di Tailscale su entrambi gli OS; test script su acquisizione, integrità, versioni, feed e packaging. Non è stata prodotta una release. |

## Evidenze

La suite completa, i conteggi finali e i comandi di verifica sono riassunti in
[VALIDATION.md](../VALIDATION.md). I log locali principali sono:

- `artifacts/provider-completion-mac-native.log`
- `artifacts/provider-completion-mac-clippy.log`
- `artifacts/provider-completion-mac-runtime.log`
- `artifacts/provider-completion-mac-real-lifecycle.log`
- `artifacts/provider-completion-frontend-tests.log`
- `artifacts/provider-completion-frontend-build.log`
- `artifacts/provider-completion-script-tests.log`
- `artifacts/provider-completion-live-integrations.log`
- `artifacts/provider-completion-linux-live-integrations.log`
- `artifacts/provider-completion-real-hchat.log`
- `artifacts/provider-completion-linux-real-hchat.log`
- `artifacts/provider-completion-pages-qa.json`
- `artifacts/provider-completion-chat-qa.log`
- `artifacts/provider-completion-download-qa.log`
- `artifacts/provider-completion-extensions-qa.log`
- `artifacts/provider-completion-linux/` per le altre evidenze Linux copiate.

Le prove Linux usano una copia isolata del sorgente. I test di eliminazione
operano su dati temporanei.

Nel flusso hChat con OpenRouter, il Mac ha completato sei richieste con
13.023 token input cumulativi e 473 output, e contesto finale misurato di 2.361
token. Linux ha completato sette richieste con 19.461 input cumulativi e 1.029
output, e contesto finale misurato di 3.732 token. Tutte le richieste avevano
usage riportato dal provider; input cached e reasoning restano sottoinsiemi,
non somme aggiuntive. Ogni host ha eseguito una sola chiamata MCP autorizzata.
La copia privata delle credenziali, i progetti, i processi e le chat di prova
sono stati eliminati al termine; le sessioni personali non sono state modificate.

Il test frontend richiede una versione supportata di Node. Suite e server
sono stati eseguiti con Node 26. La cattura PNG
del contenitore GTK di test non è disponibile per l'assenza del converter
Python Cairo; i controlli DOM nella vera WebKitGTK Linux sono stati eseguiti.
Questi limiti dell'attrezzatura di test non sono stati trattati come bug dell'app.

## Limiti della verifica

- macOS e Linux sono stati eseguiti realmente; Windows non era disponibile per
  una nuova prova fisica. I percorsi specifici di Windows sono stati revisionati,
  ma questo lavoro non equivale a un nuovo test nativo Windows.
- I controlli UI di pagina usano il codice React reale con un bridge nativo
  simulato. Le prove del core, dei gateway, del binario headless, dei driver e
  delle integrazioni sono separate ed eseguite nativamente. Non vengono
  presentate come un'unica prova completa della finestra desktop installata.
- La finestra Linux di prova usa la vera WebKitGTK della macchina. Le ulteriori
  verifiche browser su Mac usano Chromium e WebKit; non sostituiscono tutte le
  combinazioni di compositor, driver grafici o dispositivi mobili.
- CUDA, HIP e SYCL non sono stati provati su hardware dedicato in questa
  sessione. La sonda resta generica; avere verificato Metal e Vulkan non
  certifica quegli altri abbinamenti.
- I veri header Qwen main/MTP e la coppia Qwen 27B/DFlash2 su Linux
  hanno superato preflight/preset. Non è stata effettuata una nuova generazione
  completa con il modello da 27B o con tutti i metodi speculativi.
- Buffer del backend, repacking, allocazione automatica e sharing ausiliario
  complesso restano esplicitamente stimati o sconosciuti. Nessun badge equivale
  alla garanzia che qualunque modello possa essere caricato.
- Non è stato eseguito un carico deliberatamente oltre memoria disponibile,
  disabilitata la cifratura del disco o cambiata la configurazione dei servizi.

## Follow-up: limite per evento dello streaming

Su richiesta successiva, il tetto cumulativo di 2 MiB della risposta è stato
rimosso e sostituito con un limite di 8 MB (8.000.000 byte) per singolo evento
SSE assemblato. Non limita il totale della generazione né la dimensione di un
pacchetto HTTP. Le righe `data:` dello stesso evento si sommano con i newline;
le righe incomplete sono limitate separatamente. Commenti e heartbeat non
consumano progressivamente il budget. Lo stesso decoder serve generazione e
compattazione; il fallback JSON non ha un tetto equivalente in byte.

Il decoder consegna gli eventi uno alla volta: se un evento successivo nello
stesso pacchetto fallisce, testo e usage precedenti restano registrati. Nessun
tool pendente viene eseguito in seguito all'errore e un riepilogo fallito non
sostituisce il checkpoint precedente. Supportati LF, CRLF e CR anche quando
spezzati fra pacchetti, oltre al normale UTF-8 frammentato.

Verifica finale macOS: **582 test nativi passati**, 23 opt-in esclusi e Clippy
senza warning su tutti i target. I nuovi test comprendono stream complessivi
oltre 10 MB, confini esatti, eventi multilinea, tool, reasoning, usage e stato
della compattazione. La verifica non è stata ripetuta su Linux. Il
precedente risultato di 554 test riguarda il completamento dei dieci punti,
non il nuovo decoder. Nessuna modifica alle politiche di protezione memoria.

## Documentazione aggiornata

[GPU_COMPATIBILITY.md](../GPU_COMPATIBILITY.md),
[PROFILES.md](../PROFILES.md), [DISCOVERY.md](../DISCOVERY.md),
[USER_MANUAL.md](../USER_MANUAL.md) e
[PROVIDER-COMPARISON.md](../PROVIDER-COMPARISON.md) descrivono il comportamento
attuale e distinguono le funzionalità implementate dalle politiche rimandate.
