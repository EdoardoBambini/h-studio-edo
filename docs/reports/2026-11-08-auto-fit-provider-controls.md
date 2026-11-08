# Auto fit e controlli del provider — 8 novembre 2026

## Ambito

Aggiornamento locale di runtime, allocazione automatica, protezione memoria,
workflow hChat e pannello del provider. Versione dell'app invariata a 0.2.4.
Nessun push, release o avvio di GitHub Actions in questo blocco.

## Comportamento introdotto

### Runtime e Vulkan

Il runtime è llama.cpp **b12167**, commit
`240d68fcfe0c2a1f298c8e18ca181368b1914259`, recipe **4**. Il modulo Vulkan
Windows/Linux comprende il backport upstream del rilevamento ReBAR e un override
esplicito **Auto / On / Off**. Auto è il default e decide dalla memoria esposta
dal singolo device; On forza il workaround, Off ripristina realmente il percorso
ordinario, anche in presenza della vecchia variabile che forzava On.

La selezione manuale mostra **Auto recommended**. Il tuning CUDA resta manuale.
Il controllo di compatibilità considera i percorsi effettivi di main e draft:
un main CPU-only non viene bloccato da una preferenza Vulkan inutilizzata; un
draft che usa Vulkan richiede comunque il supporto necessario.

Le build distribuite richiedono il modulo verificato. Compilazione, receipt e
hash sono legati a engine, recipe, piattaforma e policy. Le release successive
riutilizzano gli archivi pubblicati originali prima di installare SDK o compilare:
archivi ricostruiti possono differire nei timestamp pur avendo lo stesso codice.
La pubblicazione usa un draft, verifica entrambi gli asset e poi pubblica con
`latest=false`. Un upload interrotto resta recuperabile; una release pubblicata
incompleta o diversa viene rifiutata.

Il sorgente senza SDK può scaricare il modulo quando la relativa release è
pubblicamente leggibile. Finché manca, può usare il runtime upstream, ma Off
incompatibile viene rifiutato esplicitamente. Il token privato dell'updater non
viene riutilizzato per questi download. Vedi [policy runtime](../RUNTIME_POLICY.md).

### Contesto e fitting

I nuovi default sono **Context Auto** e **GPU layers Auto**. Le impostazioni
esplicite già salvate vengono conservate. I nuovi profili ereditano Provider default.

| Context | GPU layers | Dimensioni adattabili |
| --- | --- | --- |
| Auto | Auto | Contesto e layer |
| Auto | All o numero | Contesto; layer espliciti conservati |
| Numero o Model limit | Auto | Layer; contesto esplicito conservato |
| Numero o Model limit | All o numero | Fitting disattivato |

Un override del profilo **Fit Off** disabilita il fitting e il retry automatico.
Auto usa un floor nativo di 4096 token, senza espandere un modello con limite
inferiore. Il valore interno riservato `1` non viene mai esposto come contesto
di un token. Prima del load l'allocazione può essere sconosciuta; dopo viene
letta dal child e pubblicata negli endpoint e usata da hChat.

Con context Auto e zero GPU layers, il main viene indirizzato alla CPU per
permettere al fitting nativo di considerare la RAM. La scelta salvata del device
e il percorso GPU dell'eventuale draft restano preservati.

### Memoria e residenza

**Maximum loaded models** è una capacità massima, inizialmente due. Il router
nativo gestisce LRU e rilascio per inattività. La fase di invio del messaggio
continua a determinare il caricamento della chat; selezione e apertura sono passive.
Il pannello offre inoltre Load e Unload manuali.

La RAM Auto adotta il budget Balanced verificato nel codice distribuito di
LM Studio 0.4.28+2: 75% dei primi 16 GiB e 85% del resto, limitato anche dalla
riserva di sistema. I limiti manuali e lo switch di protezione restano disponibili.
CPU e Metal usano per il piano iniziale anche la RAM disponibile; i device
dedicati considerano riserva e limite VRAM. Il piano resta stabile durante
modifiche del catalogo che non cambiano l'allocazione.

Il scheduler nativo considera illimitata la memoria host CPU, mentre Metal
espone un budget per processo. Per questi pool condivisi, hStudio controlla
footprint massimi/effettivi e headroom prima della co-residenza. Quando non può
confermare che i modelli stiano insieme, rilascia solo peer idle oppure attende
quelli attivi. Con protezione Off usa RAM fisica/disponibile, senza applicare il
budget Balanced o le soglie utente. I device dedicati mantengono lo scheduling
nativo. La capacità impostata non garantisce che tutti i modelli entrino insieme.

La protezione resta un controllo campionato, non un limite imposto dall'OS.
L'uso di memoria di altre app può cambiare dopo il piano iniziale. Un superamento
misurato ferma il provider e mantiene il messaggio di recupero già previsto.

### Pannello, retry e hChat

Il tag del provider apre **Provider control panel**; da fermo dice **Provider stopped**.
Il pannello mostra profili, stato, richieste attive, contesto allocato e tempo
approssimativo al rilascio idle quando noto. Apertura e polling non caricano modelli.
Start/Stop sono nel pannello; Stop con modelli presenti richiede conferma.

Un caricamento manuale Auto può essere riprovato una sola volta dopo un OOM
attribuito al tentativo corrente e il rilascio di peer confermati idle. Questo
retry non ripete richieste d'inferenza o tool e non riscrive contesti espliciti.
Il fitting nativo riduce soltanto le dimensioni lasciate Auto.

hChat mostra **Reading prompt (X%) → Read prompt** come step autonomo non
espandibile. Usa il cursore nativo `processed`, che include già la cache.
Telemetria, loading e compaction non diventano input del modello o token spesi.
Anche un ultimo evento SSE senza riga vuota mantiene progress, tool delta e testo.

I modelli hStudio esterni aggiornano l'allocazione effettiva dopo un nuovo load;
un limite client manuale più piccolo resta un cap. Lo Stop del provider locale
conserva l'owner e le conversazioni che usano modelli remoti; Quit ordinario
chiude invece l'owner. I servizi mantengono le identità OS già previste.

Il download in topbar usa una linea orizzontale da 2 px sotto l'icona, senza
cambiarne posizione o dimensioni. Progresso sconosciuto, cleanup e unità miste
restano indeterminati. Screenshot in `artifacts/download-linear-progress-topbar.png`.

## Correzioni emerse dal double-check

- Doppio conteggio della cache nel progresso del prompt.
- Evento SSE finale trattato diversamente dagli eventi intermedi.
- Contesto di un modello hStudio remoto rimasto al valore di un load precedente.
- Stop ordinario che chiudeva l'owner, interrompendo anche hChat con modelli remoti.
- Gate di caricamento trattenuto fino alla fine di risposte nonstream.
- Richieste per un modello già pronto accodate dietro caricamenti non pertinenti.
- Race nella rimozione di `waiting_load` rispetto allo sblocco del gate.
- Retry OOM applicato anche a un profilo con Fit Off.
- CPU/Metal trattati come se misurassero memoria libera globale fra child.
- CPU Auto con zero layer non adattato alla RAM per via del device ancora GPU.
- Teardown del modello asincrono dopo l'ACK di unload: occorre confermarne il rilascio.
- Metriche Home sovrascritte dall'ultimo child letto: ora contatori e tempi sono
  combinati fra residenti, mantenendo il controllo degli slot specifico per modello.
- Riepilogo Home adattato a più modelli e aggiornamento immediato del bootstrap
  della chat remota dopo i controlli, senza attendere il poll periodico.
- Release successive del medesimo runtime confrontate con archivi ricompilati
  non riproducibili invece di riutilizzare gli asset originali.

## Verifiche e limiti

La matrice finale e i conteggi sono in [VALIDATION](../VALIDATION.md). Le prove
usano dati, porte e processi isolati; modelli, impostazioni e servizi personali
non vengono sostituiti. Frontend e bridge simulati sono verificati separatamente
dal core, dai processi headless e dall'inferenza reale.

| Controllo finale | macOS | Linux |
| --- | --- | --- |
| Suite nativa completa | 620 passati | 603 passati |
| Frontend | 349 passati | 349 passati |
| Script build/runtime/release | 63 passati | 63 passati |
| TypeScript, Clippy all-targets senza warning | Passati | Passati |
| Build desktop/chat e manifest runtime inferenza | Passati | Passati |
| Manifest Tailscale incluso nell'app | Passato | Non incluso: daemon di sistema |
| Inferenza reale, lifecycle, catalogo, gateway, headless | Passati | Passati |
| Cataloghi/package pubblici, Registry, MCP privato, web | 6 passati | 6 passati |

I 25 test opt-in macOS e i 26 Linux non vengono inclusi nei conteggi di default;
i casi reali pertinenti vengono eseguiti separatamente. Le 16 combinazioni UI
usano Chromium/WebKit e bridge simulati, comprendendo la chat remota.

Evidenze locali principali: `artifacts/provider-control-native-final.log`,
`artifacts/provider-control-linux/`, `artifacts/provider-control-remote-qa.log`,
`artifacts/provider-integration-independent-results.json`,
`artifacts/runtime-policy-linux-native.json` e `artifacts/dflash-native-audit.json`.
Artefatti generati, modelli e log rimangono esclusi dalla repository.

Le prove comprendono CPU/Metal su macOS e CPU/Vulkan su Linux,
context Auto/fisso, capacità uno/due, cataloghi vuoti e modifiche hot, idle/wake,
gateway LAN/SSH, controlli manuali e hChat con cache fredda/calda. La prova Qwen
27B + DFlash2 Linux ha prodotto 87 token, con 68 dei 72 draft accettati e main/draft
sulla GPU: è uno smoke test, non un benchmark comparativo.

È stato verificato anche il fallback CPU del bundle dinamico, rendendo
indisponibile la dipendenza Vulkan in una copia temporanea. Il primo tentativo
con la fixture del vecchio layout CPU separato non era applicabile a questo
bundle; il test pertinente ha confermato selezione CPU e generazione reale.

Windows non è disponibile per una nuova esecuzione nativa in questo blocco.
Controlli statici, fixture PE/packaging e workflow non certificano tutti i driver,
GPU o account Windows. Nessun nuovo riavvio fisico pre-login, OOM intenzionale
o esecuzione completa della GUI LM Studio viene dichiarato.

## Riferimenti primari

- [llama.cpp fitting, revisione fissata](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/common/fit.cpp)
- [Scheduler nativo del runtime](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/tools/server/server-models-sched.cpp)
- [Rilevamento ReBAR upstream](https://github.com/ggml-org/llama.cpp/pull/31658)
- [Scheduler Ollama esaminato](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/server/sched.go)
- [Distribuzione ufficiale LM Studio](https://lmstudio.ai/download), artefatto macOS 0.4.28+2: analisi statica del modulo guardrail; nessuna pretesa di sorgente pubblico completo.
