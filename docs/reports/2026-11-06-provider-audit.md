# Verifica del provider — 6 novembre 2026

Questo documento registra il primo confronto. I dieci miglioramenti successivi,
con nuove verifiche su Mac e Linux, sono nel
[report di completamento](2026-11-06-provider-completion.md).

## Esito

Corrette le cause verificabili dei problemi segnalati e completato il confronto
dei percorsi interni accessibili di Ollama, LM Studio e hStudio. Le modifiche
sono state verificate prima della pubblicazione del sorgente, senza release
o aggiornamenti dell'app installata. Il lavoro sui plugin già presente nella copia di sviluppo è stato
preservato.

## Problemi e correzioni

### GGUF con quantizzazione rimossa

Il log ricevuto identifica `TYPE_Q4_0_8_8 REMOVED`. Il runtime non supporta quel
vecchio formato ripacchettato. Non è una prova di VRAM insufficiente né un
problema risolvibile aggiungendo `--jinja`.

La lettura della directory dei tensori ora riconosce le sei varianti obsolete
Q4_0/IQ4_NL prima di avviare l'inferenza, anche se il file è stato rinominato.
Per i modelli divisi controlla anche gli shard successivi, entro un budget
complessivo. Nel catalogo la compatibilità è distinta dalla stima di memoria.
L'indicazione nel nome è provvisoria: una directory dei tensori completa può
correggerla, senza cancellare restrizioni indipendenti come uno shard incompleto.

**Per usare il modello serve scaricare una conversione supportata**, per esempio
Q4_0 standard o Q4_K_M. Aggiornare hStudio o rinominare il vecchio GGUF non
converte i suoi pesi. Non è stato sostituito alcun modello personale.

### Modello completo e ausiliario

Il riconoscimento combina tipo esplicito, architettura, struttura dei tensori e
infine nome del file. In particolare, l'head MTP di Qwen mantiene architettura e
metadati simili al modello principale: la struttura distingue l'head dai pesi
completi con MTP incorporato.

Projector, adapter e draft dedicati non diventano profili chat autonomi. Un
modello linguistico piccolo e completo può invece essere sia principale sia
draft ordinario. Gli encoder/embedding esplicitamente riconosciuti restano file
validi e scaricabili, ma non vengono proposti per chat generativa. Non viene
dedotto un ruolo embedding da un titolo ambiguo.

Il parser conserva limiti di byte, conteggi e dimensioni; non carica i pesi.
Un header troncato non prevale su un'indicazione di ruolo già disponibile.
I fingerprint del vocabolario usati internamente non vengono esposti nei normali
snapshot della libreria o nei risultati di ispezione del catalogo.

### Draft e compatibilità

Il profilo offre Draft ordinario, DFlash, MTP ed EAGLE3 con etichette e candidati
coerenti. I controlli confrontano le informazioni disponibili su architettura,
dimensioni nascoste, layer di estrazione, token speciali e assegnazione dei token.
EAGLE3 mantiene le proprie regole di mapping del vocabolario. Anche gli array
di layer INT32 prodotti dal converter GGUF vengono letti correttamente.

Sono rifiutate incompatibilità dimostrabili; metadati assenti non costituiscono
una certificazione. Il runtime mantiene i controlli finali. Non è stato copiato
il rapporto di dimensioni usato da LM Studio come filtro universale: da solo
non dimostra compatibilità. File principale e ausiliario possono stare in
cartelle diverse.

### Errori di caricamento e risposte vuote

Il generico errore HTTP 500 `model ... failed to load` può includere una causa
stabile ricavata dai log del tentativo pertinente: formato rimosso, memoria,
tensori mancanti, architettura, file invalido, accesso negato o libreria mancante.
La correlazione usa modello, porta del processo e intervallo della richiesta.
Con tentativi sovrapposti o informazioni insufficienti conserva l'errore
originale. Non espone percorsi, segreti o log grezzi, e non altera status, tipo
o campi extra della risposta upstream. Non aggiunge retry automatici.

Una generazione conclusa senza risposta e senza chiamate strutturate ai tool
ora fallisce esplicitamente; vale anche per una risposta composta solo da
reasoning. Reasoning parziale e token riportati restano conservati e l'errore
segue il normale percorso del flusso chat. Questo evita il falso successo
`Worked for 2s` senza risultato, senza rieseguire operazioni del modello.

### Device, rete e metadati esterni

- La prima discovery Windows può richiedere 90 secondi, come nel caso documentato
  nel codice Ollama per la scansione delle DLL da parte di Defender. Le sonde dei
  moduli restano cancellabili e i processi terminati vengono raccolti. Non sono
  stati aggiunti SDK o backend globali.
- Gli indirizzi LAN pubblicizzati escludono APIPA `169.254.*` e indirizzi overlay
  Tailscale. Questo non amplia le autorizzazioni di rete né cambia il binding
  esplicito richiesto dall'utente.
- Per il singolo modello esterno selezionato, un catalogo OpenAI minimale può
  essere integrato con i metadati nativi LM Studio/Ollama. ID e istanze devono
  corrispondere esattamente; ambiguità, redirect e risposte troncate sono rifiutati.
  Le sonde hanno limiti di dimensione e tempo e non caricano modelli. Il massimo
  di training non viene spacciato per contesto attualmente allocato. Un booleano
  thinking non produce livelli Low/Medium/High inventati.

## Confronto delle altre aree

La [matrice del confronto](../PROVIDER-COMPARISON.md) riporta sorgenti, evidenza e
decisione per ciascuna area: scheduler, caricamento/scaricamento, RAM/VRAM,
installazione backend, API, accessi locali/remoti, chat remota, download,
aggiornamenti e servizi dei tre OS.

Sono mantenute le politiche intenzionali di hStudio: un profilo residente,
caricamento solo su richiesta, timeout che considera attivi anche reasoning e
richieste non streaming, protezione RAM/VRAM configurabile, autenticazione LAN,
SSH su loopback sopra Tailscale e separazione della chat remota. Copiare
automaticamente riduzioni del contesto, residenza multipla o account di servizio
diversi cambierebbe il comportamento scelto, senza risolvere i problemi trovati.

La protezione di memoria è campionata: può fermare il provider dopo una soglia,
ma non è un tetto di allocazione imposto dal sistema operativo. Su memoria
unificata la stessa allocazione non viene sommata due volte.

## Verifiche eseguite

| Verifica | macOS | Linux |
| --- | --- | --- |
| Suite nativa di libreria | 528 passati; 21 opzionali esclusi | 512 passati; 21 opzionali esclusi |
| Inferenza CPU, rilascio per inattività e risveglio | 2/2 | 2/2 |
| Gateway LAN/SSH e autenticazione | 1/1 | 1/1 |
| Processo headless, controllo e cambio profili | 1/1 | 1/1 |
| Inferenza GPU con verifica dei layer | Metal, 31/31 | Vulkan, 31/31 |

Inoltre: 308 test frontend, 53 test degli script, TypeScript, Clippy su tutti i
target con warning bloccanti, build di produzione desktop e chat remota. Restano
gli avvisi Vite sulla dimensione dei bundle, che non impediscono la build.
Due review finali indipendenti in sola lettura non hanno trovato altre
regressioni concrete nei percorsi modificati.

Sono stati verificati gli header reali del Qwen principale e dell'head MTP.
Su Linux la coppia Qwen 27B + DFlash2 ha superato lettura,
compatibilità e generazione del preset **senza caricare i pesi**. Il test GPU
reale usa invece SmolLM2 135M, per verificare la catena senza occupare decine di
gigabyte. Non è un test di velocità o qualità del Qwen/DFlash.

I test Linux sono eseguiti in una copia isolata, con dati
e porte temporanei. Non hanno installato servizi, cambiato l'app personale,
modificato modelli o toccato SSH/Tailscale. Sul Mac sono stati usati gli stessi
criteri di isolamento. I processi dei test vengono chiusi al termine.

Durante la verifica sono stati corretti due fixture non portabili. Il primo
tentativo Linux aveva inoltre risorse runtime copiate nella posizione errata
del test: sistemata la copia isolata, i test reali sono passati. L'asserzione
sull'offload richiede log livello 4, perché il livello normale non mostra il
conteggio dei layer; entrambi i test GPU finali lo confermano. Un tentativo Mac
con un ID device non enumerato è stato corretto usando l'ID effettivo `MTL0`.

## Limiti e riscontri futuri

- Windows non era disponibile per una nuova esecuzione nativa. I controlli
  portabili non sostituiscono una prova GPU o un nuovo riavvio Windows.
- Non sono stati eseguiti riavvii fisici né reinstallazioni privilegiate dei
  servizi. Le prove headless e le suite di ownership/IPC non certificano tutte
  le configurazioni di login, cifratura o montaggio dei dischi.
- Il confronto LM Studio riguarda codice estratto dal pacchetto ufficiale
  macOS ARM64 0.4.28+2 e replay isolato del classificatore esaminato. Il backend
  nativo proprietario finale non è stato decompilato integralmente. Ollama è
  stato esaminato al commit riportato nel confronto.
- Identificatori GPU persistenti PCI/UUID e inizializzazioni complete isolate
  per tutte le combinazioni CUDA/HIP/SYCL richiedono ulteriore copertura hardware.
  La semplice enumerazione di un device non prova l'esecuzione di tutti i kernel.

Le evidenze locali sono in `artifacts/provider-comparison-*.log`,
`artifacts/provider-comparison-linux/`,
`artifacts/provider-comparison-mac-metal-native-smoke.json` e
`artifacts/lmstudio-role-audit-20261106/`. Questi artefatti di sviluppo sono
esclusi da Git; questo report e il confronto restano nella documentazione.
