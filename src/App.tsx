import { ImageProfileEditor } from "./ImageProfileEditor";
import { IMAGE_PROFILE_PREFIX, type ImageProfile } from "./lib/imageProfiles";
import { getVersion } from "@tauri-apps/api/app";
import { version as packageVersion } from "../package.json";
import { ActivityIndicator } from "./ActivityIndicator";
import { aggregateChatIndicator, useChatIndicators } from "./lib/chatIndicators";
import { BootLimitations } from "./BootLimitations";
import { TailscaleBeforeLoginDialog } from "./TailscaleBeforeLoginDialog";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, DEFAULT_SETTINGS, isNative, listenAgentEvents } from "./lib/bridge";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  ModelProfile,
  ImageCatalogEntry,
  SystemServiceStatus,
  StartPage,
} from "./lib/types";
import { useAppTheme } from "./lib/theme";
import { useModelAutoScan } from "./lib/useModelAutoScan";
import { chatProfileModelReason, draftMethodLabel } from "./lib/draftModels";
import { Icon, type IconName } from "./icons";
import {
  Badge,
  Button,
  ControlHint,
  Empty,
  Field,
  Modal,
  Notice,
  PageHeading,
  Panel,
  Select,
  Tooltip,
  Setting,
  StatCard,
  Switch,
  bytes,
  number,
} from "./ui";
import { Connections } from "./Connections";
import { RuntimeLog } from "./RuntimeLog";
import { SettingsWorkspace, SettingsSection } from "./SettingsWorkspace";
import { ChatPreferences } from "./ChatPreferences";
import { AboutModal } from "./AboutModal";
import { listen } from "@tauri-apps/api/event";
import { Models } from "./Models";
import { hasConfiguredVision, localModelCapabilities, ModelCapabilityList } from "./ModelCapabilities";
import { DownloadPanel } from "./DownloadPanel";
import { pageLocation, locationKey, sameLocation, visitLocation, forgetChatLocation, rememberLocationScroll, restoreLocationScroll, type AppLocation, type AppPage } from "./lib/navigation";
import "./workspaces.css";
import { ProfileEditor, newProfile, CONTEXT_PRESETS } from "./ProfileEditor";
import { RunnerControls } from "./RunnerControls";
import { DesktopSurface, desktopPlatform, WindowControls } from "./DesktopChrome";
import { AUTO_CONTEXT, AUTO_CONTEXT_LABEL, resolveModelContext, contextLabel, declaredModelContext, isAutoContext } from "./lib/modelContext";
import {
  bootServiceFailureReason,
  bootStartupBlockedReason,
  DESKTOP_STARTUP_FIELDS as STARTUP_FIELDS,
  hasDesktopStartupDraft,
  runnerControlState,
} from "./lib/runnerControls";
import { memoryPresentation } from "./lib/memory";
import { MEMORY_PROTECTION_MODES } from "./lib/memoryProtection";
import { gpuMemoryAttributionDescription, memoryAttributionDescription, memoryPercent } from "./lib/resourceUsage";
import { ResourceBar } from "./ResourceBar";
import { inferenceDefaultReason, modelDeletionReason, profileMutationReason, profileUpdateReason, runtimeConfigurationLocked, runtimeDraftReason, memoryFitUpdateReason, type HotRuntimeField } from "./lib/mutationPolicy";
import { Presence, PresenceList } from "./Presence";
import { MemoryProtectionSettings } from "./MemoryProtectionSettings";
import { DeviceSelect, GpuLayersSelect, useRuntimeDevices } from "./InferenceControls";
import { runtimeTweakAvailability } from "./lib/runtimeDevices";
import { AccelerationSettings, AccelerationStartupPrompt } from "./AccelerationSetup";
import { useAccelerationSetup } from "./lib/useAccelerationSetup";
import { RemoteChatDialog } from "./RemoteChatDialog";
import { migrateTailscaleSshHost } from "./lib/connections";
import { FieldErrors, reportFieldError, clearFieldError } from "./FieldErrors";
import { Spinner } from "./Spinner";
import type { ManualAction } from "./lib/manual";
import { UpdaterButton, UpdateSettings } from "./UpdaterButton";
import "./typography.css";
import "./styles.css";
import "./runner-controls.css";
import "./theme.css";

const Harness = lazy(() => import("./Harness").then(module => ({default: module.Harness})));
const Integrations = lazy(() => import("./Integrations").then(module => ({default: module.Integrations})));
const UserManual = lazy(() => import("./UserManual").then(module => ({default: module.UserManual})));
type Page = AppPage;
type Toast = { id: number; text: string; error: boolean };
const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "overview", label: "Home", icon: "home" },
  { id: "agent", label: "hChat", icon: "message" },
  { id: "library", label: "Models", icon: "model" },
  { id: "connections", label: "API access", icon: "network" },
  { id: "integrations", label: "Extensions", icon: "blocks" },
];
const SIDEBAR_PAGES: Page[] = ["agent", "help", "library", "integrations", "connections", "settings"];
const PAGE_ORDER: Page[] = [...NAV.map(item => item.id), "help", "settings"];
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
function normalizedSettings(value: Settings): Settings {
  return {
    ...DEFAULT_SETTINGS,
    ...value,
    theme: ["system", "light", "dark"].includes(value.theme) ? value.theme : "system",
    startPage: value.startPage==="discover" ? "library" : NAV.some(item => item.id === value.startPage) ? value.startPage : "overview",
    modelProfiles: value.modelProfiles || [],
    imageProfiles: value.imageProfiles || [],
    lanAccess: { ...DEFAULT_SETTINGS.lanAccess, ...value.lanAccess },
    sshAccess: { ...DEFAULT_SETTINGS.sshAccess, ...value.sshAccess },
    remoteChat: { ...DEFAULT_SETTINGS.remoteChat, ...value.remoteChat },
    chat: {...DEFAULT_SETTINGS.chat, ...value.chat},
  };
}
export default function App() {
  const native = isNative();
  const [appVersion, setAppVersion] = useState(packageVersion);
  const [manualPanelRequest, setManualPanelRequest] = useState(0);
  useEffect(() => {
    if (native) void getVersion().then(setAppVersion).catch(() => {});
  }, [native]);
  const chatIndicators = useChatIndicators(native);
  const platform = desktopPlatform(typeof navigator === "undefined" ? "" : navigator.userAgent);
  const contentRef = useRef<HTMLDivElement>(null);
  const criticalNoticesRef = useRef<HTMLDivElement>(null);
  const [powerModal, setPowerModal] = useState(false);
  const [powerBusy, setPowerBusy] = useState(false);
  const [powerError, setPowerError] = useState<string | null>(null);
  const [powerEnabled, setPowerEnabled] = useState<boolean | null>(null);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [aboutOpen, setAboutOpen] = useState(false);
  const menuAction = useRef<(action: string) => void>(() => {});
  const [chatRemoteOpen, setChatRemoteOpen] = useState(false);
  const [chatRemoteSection,setChatRemoteSection]=useState<"lan"|"tailscale">("lan");
  const [chatRemoteBusy, setChatRemoteBusy] = useState(false);
  const [serverAddresses, setServerAddresses] = useState<string[]>([]);
  const [serverUsername, setServerUsername] = useState<string | undefined>();
  const [preferredAddress, setPreferredAddress] = useState<string | undefined>();
  const [page, setPage] = useState<Page>("overview");
  const [location, setLocation] = useState<AppLocation>({page:"overview"});
  const locationRef=useRef(location); locationRef.current=location;
  const lastVisited=useRef(new Map<Page,AppLocation>());
  const [requestedIntegration, setRequestedIntegration] = useState<string | null>(null);
  const [chatCreationRequest, setChatCreationRequest] = useState<{id: number; text: string} | null>(null);
  const chatCreationSequence = useRef(0);
  const pendingChatCreation = useRef<{destination: AppLocation; text: string} | null>(null);
  const startupPageApplied = useRef(false);
  const userNavigated = useRef(false);
  const [pageMotion, setPageMotion] = useState<"up" | "down" | "none">("none");
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const settingsRef = useRef(settings);
  const [settingsDraft, setSettingsDraft] =
    useState<Settings>(DEFAULT_SETTINGS);
  const settingsDraftRef = useRef(settingsDraft);
  settingsDraftRef.current = settingsDraft;
  const settingsDirty =
    JSON.stringify(settingsDraft) !== JSON.stringify(settings);
  const pendingNavigationRef = useRef<AppLocation | null>(null);
  const [pendingNavigation, setPendingNavigation] = useState<AppLocation | null>(null);
  pendingNavigationRef.current = pendingNavigation;
  const [settingsSaveError, setSettingsSaveError] = useState<string | null>(
    null,
  );
  const [creatingProfile, setCreatingProfile] = useState(false);
  const [profileModelPath, setProfileModelPath] = useState("");
  const [settingsReady, setSettingsReady] = useState(!native);
  const appearanceTheme = settingsReady ? (page === "settings" ? settingsDraft.theme : settings.theme) : undefined;
  const resolvedTheme = useAppTheme(appearanceTheme);
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [runnerOperation, setRunnerOperation] = useState<"starting" | "stopping" | null>(null);
  const pending = useRef(new Set<string>());
  const snapshotPending = useRef(false);
  const serviceStatusRequest = useRef(0);
  const [error, setError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [library, setLibrary] = useState<ScannedModel[]>([]);
  const [detail, setDetail] = useState<ScannedModel | null>(null);
  const [modelSelection, setModelSelection] = useState<string | undefined>();
  const [connectionMode, setConnectionMode] = useState<"local" | "lan" | "ssh">("local");
  const [confirmModelDelete, setConfirmModelDelete] = useState(false);
  const [editingProfile, setEditingProfile] = useState<ModelProfile | null>(
    null,
  );
  const [editingImageProfile, setEditingImageProfile] = useState<ImageProfile | null>(null);
  const [serviceStatus, setServiceStatus] =
    useState<SystemServiceStatus | null>(null);
  const [serviceStatusChecking, setServiceStatusChecking] = useState(native);
  const [serviceStatusError, setServiceStatusError] = useState<string | null>(
    null,
  );
  const [confirmMacTailscaleBoot, setConfirmMacTailscaleBoot] = useState(false);
  const notify = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, text, error }]);
    window.setTimeout(
      () => setToasts((t) => t.filter((x) => x.id !== id)),
      6500,
    );
  }, []);
  const [confirmAccelerationRestart, setConfirmAccelerationRestart] = useState(false);
  const acceleration = useAccelerationSetup({
    enabled: native && settingsReady,
    canPrompt: settings.device !== "none" && !settings.runnerPath && !settingsDirty &&
      !powerModal && !creatingProfile && !editingProfile && !editingImageProfile && !detail && !chatRemoteOpen &&
      !confirmMacTailscaleBoot && !pendingNavigation && !confirmAccelerationRestart,
    onError: text => notify(text, true),
  });
  const runtimeDeviceKey = JSON.stringify([settings.runnerPath, settings.vulkanMemoryWorkaround,
    settings.cudaLargerLaunchQueues, snapshot?.runner.runtimePath,
    acceleration.status?.phase === "ready" ? acceleration.status.candidate?.id : ""]);
  const runtimeDevices = useRuntimeDevices(runtimeDeviceKey, native && settingsReady && (page === "settings" || page === "library" || !!editingProfile));
  const runtimeTweaks = runtimeTweakAvailability(runtimeDevices.report, settingsDraft);
  useEffect(() => { void acceleration.refresh(); }, [acceleration.refresh, snapshot?.runner.runtimePath, snapshot?.runner.pid]);
  const refresh = useCallback(async () => {
    if (!native || snapshotPending.current) return;
    snapshotPending.current = true;
    try {
      const next = await api.getSnapshot();
      setSnapshot(next);
      setLibrary(next.library || []);
      setError(null);
    } catch (e) {
      setError(message(e));
    } finally {
      snapshotPending.current = false;
    }
  }, [native]);
  const setChatSharing = async (enabled: boolean) => {
    if (pending.current.has("settings") || pending.current.has("chat-sharing")) throw new Error("Wait for the settings update to finish.");
    pending.current.add("chat-sharing");
    setChatRemoteBusy(true);
    try {
      const status = await api.setChatRemoteEnabled(enabled);
      const remoteChat = {enabled: status.enabled,port: status.port};
      // Sharing applies immediately without saving or discarding other settings edits.
      settingsRef.current = {...settingsRef.current, remoteChat};
      setSettings((current) => ({...current, remoteChat}));
      setSettingsDraft((current) => ({...current, remoteChat}));
      return status;
    } finally { pending.current.delete("chat-sharing"); setChatRemoteBusy(false); }
  };
  const [lanStatus, setLanStatus] = useState<import("./lib/types").LanAccessStatus | null>(null);
  const [desktopNeedsRestart, setDesktopNeedsRestart] = useState(false);
  const refreshServices = useCallback(async () => {
    if (!native) return;
    const request = ++serviceStatusRequest.current;
    setServiceStatusChecking(true);
    await Promise.allSettled([
      api.getLanAccess().then(value => {
        if (request === serviceStatusRequest.current) {
          setLanStatus(value);
          setServerAddresses(value.addresses || []);
          setPreferredAddress(value.preferredAddress || undefined);
        }
      }),
      api.getConnectionIdentity().then(value => {
        if (request === serviceStatusRequest.current) {
          setServerUsername(value.username || undefined);
          setDesktopNeedsRestart(false);
        }
      }).catch(error => {
        if (request === serviceStatusRequest.current &&
            /not found|unknown command|not registered/i.test(String(error))) {
          setDesktopNeedsRestart(true);
        }
      }),
      api
        .getSystemServiceStatus()
        .then((value) => {
          if (request !== serviceStatusRequest.current) return;
          setServiceStatus(value);
          setServiceStatusError(null);
        })
        .catch((error) => {
          if (request !== serviceStatusRequest.current) return;
          setServiceStatusError(message(error));
        })
        .finally(() => {
          if (request === serviceStatusRequest.current)
            setServiceStatusChecking(false);
        }),
    ]);
  }, [native]);
  const adoptSettings = (
    incoming: Settings,
    reset = false,
    submitted?: Settings,
    forceStartupValues = false,
  ) => {
    const saved = normalizedSettings(incoming);
    const previous = settingsRef.current;
    settingsRef.current = saved;
    setSettings(saved);
    const exposedPaths = new Set(
      saved.modelProfiles
        .filter((profile) => profile.enabled)
        .map((profile) => profile.modelPath),
    );
    setLibrary((files) =>
      files.map((file) => ({ ...file, exposed: exposedPaths.has(file.path) })),
    );
    setSettingsDraft((draft) => {
      if (reset) return saved;
      const dirty = Object.fromEntries(
        Object.entries(draft).filter(
          ([key, value]) =>
            !(
              forceStartupValues &&
              STARTUP_FIELDS.includes(key as (typeof STARTUP_FIELDS)[number])
            ) &&
            JSON.stringify(value) !==
              JSON.stringify((submitted || previous)[key as keyof Settings]),
        ),
      );
      return { ...saved, ...dirty };
    });
  };
  useEffect(() => {
    if (!native) return;
    let active = true;
    api
      .getSettings()
      .then((s) => {
        if (active) {
          adoptSettings(s, true);
          if (!startupPageApplied.current && !userNavigated.current) {
            const initialPage = normalizedSettings(s).startPage as Page;
            setPage(initialPage);
            setLocation({page:initialPage});
            setPageHistory([{page:initialPage}]);
            setHistoryIndex(0);
          }
          startupPageApplied.current = true;
          setSettingsReady(true);
        }
      })
      .catch((e) => setError(message(e)));
    void refresh();
    void refreshServices();
    const timer = window.setInterval(() => void refresh(), 2500);
    const serviceTimer = window.setInterval(() => void refreshServices(), 5000);
    return () => {
      active = false;
      clearInterval(timer);
      clearInterval(serviceTimer);
    };
  }, [native, refresh, refreshServices]);
  useEffect(() => {
    if (page === "settings" || page === "connections") void refreshServices();
  }, [page, refreshServices]);
  const action = async (
    key: string,
    fn: () => Promise<unknown>,
    success?: string,
  ) => {
    if (pending.current.has(key)) return;
    if (key === "settings" && pending.current.has("service")) {
      notify(
        "Wait for the boot startup update to finish before saving settings.",
        true,
      );
      return;
    }
    if (key === "runner") {
      setRunnerOperation(running ? "stopping" : "starting");
    }
    pending.current.add(key);
    setBusy((v) => ({ ...v, [key]: true }));
    try {
      await fn();
      if (success) notify(success);
      void refresh();
    } catch (e) {
      notify(message(e), true);
    } finally {
      // A failed engine start can leave its service alive and retrying. Refresh
      // its owner even on failure so Stop remains available in the app.
      if (key === "runner") {
        await refreshServices();
        setRunnerOperation(null);
      }
      pending.current.delete(key);
      setBusy((v) => ({ ...v, [key]: false }));
    }
  };
  const persist = async (next: Settings, reset = false) => {
    const saved = await api.saveSettings(next);
    adoptSettings(saved, false, reset ? next : undefined);
    return saved;
  };
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      notify("Copied");
    } catch {
      notify("Clipboard unavailable. Select and copy the text manually.", true);
    }
  };
  const runner = snapshot?.runner;
  const importantRunnerError = runner?.error || null;
  useLayoutEffect(() => {
    const element = criticalNoticesRef.current;
    if (!element) return;
    const root = element.closest<HTMLElement>(".app");
    const measure = () => {
      const bounds = element.getBoundingClientRect();
      if (bounds.height > 0) root?.style.setProperty("--toast-top", `${bounds.bottom + 2}px`);
      else root?.style.removeProperty("--toast-top");
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    window.addEventListener("resize", measure);
    return () => { observer.disconnect(); window.removeEventListener("resize", measure); root?.style.removeProperty("--toast-top"); };
  }, []);
  const { running, runnerReady, transitioning } = runnerControlState(
    runner,
    serviceStatus,
  );
  const configurationLocked = runtimeConfigurationLocked(runner, running, !!busy.runner || !!busy.service);
  useEffect(() => {
    void refreshServices();
  }, [running, runner?.pid, refreshServices]);
  const loaded =
    snapshot?.models.filter((m) => ["loaded", "running"].includes(m.state)) ||
    [];
  const activeModel = loaded.length === 1 ? loaded[0] : undefined;
  const gpu = snapshot?.system.gpu;
  const memory = memoryPresentation(snapshot?.system);
  const profiles = settings.modelProfiles;
  const imageProfiles = settings.imageProfiles ?? [];
  const imageModels = snapshot?.imageModels ?? [];
  const enabledProfiles = [...profiles, ...imageProfiles].filter(profile => profile.enabled);
  const processing =
    snapshot?.slots.filter((s) =>
      ["processing", "generating", "busy"].includes(s.state),
    ) || [];
  const nativeReason =
    "Open the desktop app to access local files and the provider.";
  const loginStartupReason = import.meta.env.DEV
    ? "Login startup requires a stable local native build. Development mode depends on Vite and cannot start by itself at login. Build with npm run tauri -- build --no-bundle, then open that app to configure startup."
    : undefined;
  const bootLoginStartupReason =
    import.meta.env.DEV && !settings.runnerBeforeLogin && !settings.appAutostart
      ? "Configure desktop startup from a locally built native app. Development mode cannot register itself at login."
      : undefined;
  const bootServiceDetails = serviceStatusError || serviceStatus?.warning ||
    (serviceStatus && (!serviceStatus.supported || (serviceStatus.installed && !serviceStatus.controlReady)) ? serviceStatus.reason : null);
  const bootServiceIssue = bootServiceDetails
    ? `Provider before login needs attention. ${bootServiceDetails}`
    : (settings.runnerBeforeLogin && serviceStatus && !serviceStatus.installed ? "To restore \"Provider before login\", turn this switch off and on again. Its system service is missing, so hStudio cannot start automatically before you sign in." : null);
  const bootOwnerFailure = bootServiceFailureReason(settings.runnerBeforeLogin, runner, serviceStatus);
  const ownerUnavailableReason = bootOwnerFailure
    ? "Provider before login could not start. Open Settings → Desktop startup to repair it."
    : undefined;
  const bootStartupReason = bootStartupBlockedReason({
    native,
    settingsReady,
    service: serviceStatus,
    checking: serviceStatusChecking,
    error: serviceStatusError,
    running,
    transitioning,
    busy: !!busy.service || !!busy.settings || !!busy.runner,
    startupDirty: hasDesktopStartupDraft(settings, settingsDraft),
    environmentReason: bootLoginStartupReason,
  });
  const configReason = !settingsReady
    ? "Settings are loading."
    : busy.service
      ? "Wait for the boot startup update to finish."
      : busy.settings || busy["delete-model"]
      ? "A settings operation is in progress."
      : runner?.mutation?.catalogUpdating
        ? "The model catalog is updating."
      : undefined;
  const profileEditorBlockedReason = !native ? nativeReason : configReason;
  const profileReason = (profile?: ModelProfile) => !native ? nativeReason
    : configReason || profileMutationReason(profile, runner, ownerUnavailableReason);
  const inferenceReason = (field: HotRuntimeField) => !native ? nativeReason
    : configReason || inferenceDefaultReason(field, settings.modelProfiles, runner, ownerUnavailableReason);
  const memoryFitReason = (kind: "ram" | "vram" | "all") => memoryFitUpdateReason(
    settings.memoryProtectionMode === "off" ? settingsDraft : settings,
    runner, runtimeDevices.report, kind, ownerUnavailableReason,
  );
  const settingsApplyReason = !native ? nativeReason : configReason || runtimeDraftReason(settings, settingsDraft, runner, running, ownerUnavailableReason, runtimeDevices.report, snapshot?.system.memoryTotalBytes);
  const memoryModeBlockedReasons = Object.fromEntries(MEMORY_PROTECTION_MODES.map(mode => [mode,
    runtimeDraftReason(settings, {...settingsDraft, memoryProtectionMode: mode}, runner, running, ownerUnavailableReason, runtimeDevices.report, snapshot?.system.memoryTotalBytes),
  ]));
  const downloadHistoryReason = snapshot?.downloadQueueError
    ? `Download history could not be loaded: ${snapshot.downloadQueueError}`
    : snapshot?.downloadQueueReady === false
      ? "Wait for the download history to finish loading before deleting model files."
      : undefined;
  const modelDeletionBlocked = !native
    ? "Model deletion requires the desktop app."
    : configReason || downloadHistoryReason || modelDeletionReason(detail, settings.modelProfiles, runner, ownerUnavailableReason);
  useModelAutoScan({enabled:native && settingsReady && !busy.settings && !busy.service && !busy["delete-model"] && runner?.ownerConnected !== false,
    active:page === "library",directories:settings.modelDirectories,scan:api.scanModels,onScanned:setLibrary});
  const [pageHistory, setPageHistory] = useState<AppLocation[]>([{page:"overview"}]);
  const [historyIndex, setHistoryIndex] = useState(0);
  const navigationHistory=useRef({history:pageHistory,index:historyIndex});
  navigationHistory.current={history:pageHistory,index:historyIndex};
  const historyTarget = useRef<number | null>(null);
  const showPage = (next: AppLocation) => {
    next = pageLocation(next);
    const current=locationRef.current;
    rememberLocationScroll(current,contentRef.current);
    lastVisited.current.set(current.page,current);
    lastVisited.current.set(next.page,next);
    if (next.page !== page) setPageMotion(PAGE_ORDER.indexOf(next.page)>PAGE_ORDER.indexOf(page)?"up":"down");
    else setPageMotion("none");
    if(historyTarget.current!==null) { navigationHistory.current.index=historyTarget.current;setHistoryIndex(historyTarget.current); historyTarget.current=null; }
    else { const update=visitLocation(navigationHistory.current.history,navigationHistory.current.index,next);navigationHistory.current=update;setPageHistory(update.history);setHistoryIndex(update.index); }
    setPage(next.page); locationRef.current=next;setLocation(next);
    const creation = pendingChatCreation.current;
    pendingChatCreation.current = null;
    if (creation && sameLocation(creation.destination, next)) {
      setChatCreationRequest({id: ++chatCreationSequence.current, text: creation.text});
    }
    pendingNavigationRef.current=null; setPendingNavigation(null);
  };
  const navigate = (next: Page | AppLocation, target: number | null = null) => {
    userNavigated.current=true;
    const destination=typeof next==="string" ? lastVisited.current.get(next)||{page:next} : next;
    if (pendingChatCreation.current && !sameLocation(pendingChatCreation.current.destination, destination)) pendingChatCreation.current = null;
    historyTarget.current=target;
    if(sameLocation(destination,locationRef.current)) { historyTarget.current=null; return; }
    if(page==="settings" && destination.page!=="settings" && settingsDirty) { setSettingsSaveError(null); pendingNavigationRef.current=destination;setPendingNavigation(destination);return; }
    showPage(destination);
  };
  const createChat = (text = "") => {
    const destination: AppLocation = {page:"agent",chatId:null};
    if (page === "settings" && settingsDirty) {
      pendingChatCreation.current = {destination, text};
      navigate(destination);
      return;
    }
    pendingChatCreation.current = null;
    setChatCreationRequest({id: ++chatCreationSequence.current, text});
    navigate(destination);
  };
  const openRailPage = (next: Page) => {
    if (next === page && SIDEBAR_PAGES.includes(next)) { setSidebarOpen(value => !value); return; }
    navigate(next);
  };
  menuAction.current = action => {
    if (action === "about") setAboutOpen(true);
    else if (action === "toggleSidebar") { if (SIDEBAR_PAGES.includes(page)) setSidebarOpen(value => !value); }
    else if (action === "newChat") createChat();
    else {
      const destinations: Record<string, Page> = {settings:"settings",manual:"help",home:"overview",chat:"agent",models:"library",apiAccess:"connections",extensions:"integrations"};
      if (destinations[action]) navigate(destinations[action]);
    }
  };
  useEffect(() => {
    if (!native) return;
    let disposed = false, unlisten: (() => void) | undefined;
    void listen<{action: string}>("hstudio-menu", event => menuAction.current(event.payload.action)).then(stop => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => { disposed = true; unlisten?.(); };
  }, [native]);
  useEffect(() => {
    const failed = (event: Event) => { const detail = (event as CustomEvent<unknown>).detail; if (typeof detail === "string") notify(detail, true); };
    window.addEventListener("hstudio-action-error", failed);
    return () => window.removeEventListener("hstudio-action-error", failed);
  }, [notify]);
  const openManualAction = (action: ManualAction) => {
    if (action === "provider") { if (native) setManualPanelRequest(value => value + 1); return; }
    if (action === "sharing") { if (native) setChatRemoteOpen(true); return; }
    const targets: Record<Exclude<ManualAction, "provider" | "sharing">, AppLocation> = {
      home: {page:"overview"}, chat: {page:"agent"}, models: {page:"library"},
      profiles: {page:"connections",section:"profiles"}, connections: {page:"connections",section:"guide"},
      plugins: {page:"integrations",section:"plugins"}, skills: {page:"integrations",section:"skills"},
      settings: {page:"settings",section:"preferences"}, startup: {page:"settings",section:"startup"}, memory: {page:"settings",section:"memory"},
      providerDefaults: {page:"settings",section:"provider-defaults"}, chatSettings: {page:"settings",section:"chat-sharing"},
      chatTools: {page:"settings",section:"chat-tools"}, chatInstructions: {page:"settings",section:"chat-instructions"}, webSearch: {page:"settings",section:"chat-search"},
    };
    navigate(targets[action]);
  };
  useLayoutEffect(()=>{
    const current=locationRef.current,root=contentRef.current;
    if(!root)return;
    let frame=0,finished=false;
    const stop=()=>{finished=true;observer.disconnect();cancelAnimationFrame(frame);clearTimeout(timeout);for(const name of ["wheel","touchstart","pointerdown","keydown"])root.removeEventListener(name,stop);};
    const attempt=()=>{frame=0;if(!finished&&restoreLocationScroll(current,root))stop();};
    const schedule=()=>{if(!frame&&!finished)frame=requestAnimationFrame(attempt);};
    const observer=new MutationObserver(schedule);
    const timeout=setTimeout(stop,20000);
    observer.observe(root,{childList:true,subtree:true});
    for(const name of ["wheel","touchstart","pointerdown","keydown"])root.addEventListener(name,stop,{passive:true});
    schedule();return stop;
  },[locationKey(location)]);
  useEffect(()=>{
    if(page!=="library"){setDetail(null);setModelSelection(undefined);}
  },[page]);
  useEffect(() => {
    setDetail(current => current ? library.find(model => model.id === current.id) || null : null);
    setModelSelection(current => current && !current.startsWith("repo:") && !library.some(model => model.id === current) ? undefined : current);
  },[library]);
  const visitChat = (chatId:string|null) => {
    const current=locationRef.current;
    if(current.page!=="agent") {
      if(lastVisited.current.get("agent")?.chatId==null && chatId) {
        const resolved:AppLocation={page:"agent",chatId};lastVisited.current.set("agent",resolved);
        const history=navigationHistory.current.history.map(item=>item.page==="agent"&&item.chatId==null?resolved:item);navigationHistory.current.history=history;setPageHistory(history);
      }
      return;
    }
    if(current.page==="agent" && current.chatId==null && chatId) {
      const resolved:AppLocation={page:"agent",chatId};
      locationRef.current=resolved;setLocation(resolved);lastVisited.current.set("agent",resolved);
      const history=navigationHistory.current.history.map((item,index)=>index===navigationHistory.current.index?resolved:item);navigationHistory.current.history=history;setPageHistory(history);
    } else navigate({page:"agent",chatId});
  };
  const deletedChatRef=useRef<(id:string)=>void>(()=>{});
  deletedChatRef.current=id=>{
    const update=forgetChatLocation(navigationHistory.current.history,navigationHistory.current.index,id);navigationHistory.current=update;setPageHistory(update.history);setHistoryIndex(update.index);
    if(lastVisited.current.get("agent")?.chatId===id)lastVisited.current.set("agent",{page:"agent",chatId:null});
    if(locationRef.current.page==="agent"&&locationRef.current.chatId===id){locationRef.current={page:"agent",chatId:null};setLocation(locationRef.current);}
  };
  const openIntegrationRef = useRef<(catalogId: string) => void>(() => {});
  openIntegrationRef.current = (catalogId) => {
    setRequestedIntegration(catalogId);
    navigate({page:"integrations",section:"plugins"});
  };
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const open = (event: Event) => {
      const id = (event as CustomEvent<{catalogId?: string}>).detail?.catalogId;
      if (id) openIntegrationRef.current(id);
    };
    window.addEventListener("hstudio-open-integrations", open);
    if (native) {
      void listenAgentEvents((event) => {
        if(disposed)return;
        if(event.kind==="session_changed"&&event.text==="deleted")deletedChatRef.current(event.sessionId);
        if(event.kind==="integration_setup_requested"&&event.text)openIntegrationRef.current(event.text);
      }).then((stop) => {
        if (disposed) stop();
        else unlisten = stop;
      }).catch((error) => {
        if (!disposed) notify(message(error), true);
      });
    }
    return () => {
      disposed = true;
      unlisten?.();
      window.removeEventListener("hstudio-open-integrations", open);
    };
  }, [native, notify]);
  const saveSettings = async (destination?: AppLocation) => {
    if (settingsApplyReason) return;
    const invalidDraftField = (section: string, field: string, explanation: string) => {
      historyTarget.current = null;
      showPage({page:"settings",section});
      requestAnimationFrame(() => reportFieldError(field, explanation));
    };
    const chatDraft = settingsDraftRef.current.chat;
    if (new TextEncoder().encode(chatDraft.systemPrompt).length > 65536) {
      invalidDraftField("chat-instructions", "global-chat-prompt", "System prompt must be at most 64 KiB."); return;
    }
    if (new TextEncoder().encode(chatDraft.searxngUrl).length > 2048) {
      invalidDraftField("chat-search", "global-search-address", "Search endpoint must be at most 2 KiB."); return;
    }
    if (chatDraft.searxngUrl.trim()) {
      try { new URL(chatDraft.searxngUrl); }
      catch { invalidDraftField("chat-search", "global-search-address", "Enter a complete search server URL."); return; }
    }
    const invalid = document.querySelector<HTMLInputElement>(".settings-layout input:invalid");
    if (invalid) { setPendingNavigation(null); invalid.reportValidity(); return; }
    if (pending.current.has("settings")) return;
    if (pending.current.has("chat-sharing")) { setSettingsSaveError("Wait for chat sharing to finish updating before saving settings."); return; }
    if (pending.current.has("service")) {
      setSettingsSaveError(
        "Wait for the boot startup update to finish before saving settings.",
      );
      return;
    }
    if (!/^(all|auto|[0-9]+)$/.test(settingsDraftRef.current.gpuLayers.trim())) {
      invalidDraftField("provider-defaults", "gpu-layers", "Use all, auto or a non-negative number of layers."); return;
    }
    const submitted = {
      ...structuredClone(settingsDraftRef.current),
      runnerBeforeLogin: settingsRef.current.runnerBeforeLogin,
      remoteChat: settingsRef.current.remoteChat,
    };
    pending.current.add("settings");
    setBusy((value) => ({ ...value, settings: true }));
    setSettingsSaveError(null);
    try {
      await persist(submitted, true);
      void refreshServices();
      void refresh();
      notify("Settings saved.");
      if (destination && pendingNavigationRef.current === destination) {
        if (
          JSON.stringify(settingsDraftRef.current) === JSON.stringify(submitted)
        )
          showPage(destination);
        else
          setSettingsSaveError(
            "Settings saved. Review the edits made during saving before leaving.",
          );
      }
    } catch (error) {
      setSettingsSaveError(null);
      notify(message(error), true);
    } finally {
      pending.current.delete("settings");
      setBusy((value) => ({ ...value, settings: false }));
    }
  };
  useEffect(() => {
    if (!settingsDirty) return;
    const guard = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", guard);
    return () => window.removeEventListener("beforeunload", guard);
  }, [settingsDirty]);
  const availableModels = library.filter(
    (model) => !chatProfileModelReason(model),
  );
  const createProfile = (model: ScannedModel) => {
    if (chatProfileModelReason(model)) return;
    const profile = newProfile(model, settings.contextSize);
    let suffix = 2;
    while ([...profiles, ...imageProfiles].some(existing => existing.apiAlias === profile.apiAlias))
      profile.apiAlias = `${model.id}-${suffix++}`;
    setCreatingProfile(false);
    setEditingProfile(profile);
  };
  const availableImageModels = imageModels.filter(model => !model.repairNeeded);
  const createImageProfile = (model: ImageCatalogEntry) => {
    if (model.repairNeeded) return;
    const base = model.name.replace(/[^a-zA-Z0-9_.-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 128) || "image-model";
    let apiAlias = base;
    for (let suffix = 2; [...profiles, ...imageProfiles].some(profile => profile.apiAlias === apiAlias); suffix++)
      apiAlias = `${base}-${suffix}`;
    setCreatingProfile(false);
    setEditingImageProfile({id: crypto.randomUUID(), name: model.name, apiAlias, imageModelId: model.id, enabled: true});
  };
  const openProfilePicker = () => {
    setProfileModelPath(availableModels[0]?.path || (availableImageModels[0] ? IMAGE_PROFILE_PREFIX + availableImageModels[0].id : ""));
    setCreatingProfile(true);
  };
  const requestAccelerationRestart = () => {
    acceleration.closePrompt();
    setConfirmAccelerationRestart(true);
  };
  const accelerationControls = {
    status: acceleration.status,
    onInstall: acceleration.install,
    onCancel: acceleration.cancel,
    onRestart: requestAccelerationRestart,
    onError: acceleration.onError,
    disabledReason: configReason || (busy.runner || transitioning ? "The provider is changing state." : undefined) ||
      (settings.runnerPath !== settingsDraft.runnerPath ? "Save the provider path before preparing acceleration." : undefined),
  };
  const [choosingModelFolders, setChoosingModelFolders] = useState(false);
  const addFolders = () =>
    action("settings", async () => {
      setChoosingModelFolders(true);
      let paths: string[];
      try {
        await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
        paths = await api.chooseDirectories();
      } finally {setChoosingModelFolders(false);}
      if (!paths.length) return;
      await persist({
        ...settingsRef.current,
        modelDirectories: [
          ...new Set([...settingsRef.current.modelDirectories, ...paths]),
        ],
      });
    });
  const removeFolder = (path: string) =>
    void action("settings", async () => {
      await persist({
        ...settingsRef.current,
        modelDirectories: settingsRef.current.modelDirectories.filter(
          (p) => p !== path,
        ),
      });
    });
  const saveProfile = (profile: ModelProfile) =>
    void action(
      "settings",
      async () => {
        const current = settingsRef.current;
        const creating = !current.modelProfiles.some(p => p.id === profile.id);
        const next = current.modelProfiles.some((p) => p.id === profile.id)
          ? current.modelProfiles.map((p) =>
              p.id === profile.id ? profile : p,
            )
          : [...current.modelProfiles, profile];
        await persist({ ...current, modelProfiles: next });
        setEditingProfile(null);
        if (creating) navigate({page:"connections",section:"profiles"});
      },
      "API profile saved.",
    );
  const saveImageProfile = (profile: ImageProfile) =>
    void action("settings", async () => {
      const current = settingsRef.current;
      const profiles = current.imageProfiles ?? [];
      const creating = !profiles.some(item => item.id === profile.id);
      await persist({...current, imageProfiles: creating ? [...profiles, profile] : profiles.map(item => item.id === profile.id ? profile : item)});
      setEditingImageProfile(null);
      if (creating) navigate({page:"connections",section:"profiles"});
    }, "API profile saved.");
  const deleteImageProfile = (id: string) =>
    void action("settings", async () => {
      const current = settingsRef.current;
      await persist({...current, imageProfiles: (current.imageProfiles ?? []).filter(item => item.id !== id)});
      setEditingImageProfile(null);
    }, "API profile deleted.");
  const deleteProfile = (id: string) =>
    void action(
      "settings",
      async () => {
        await persist({
          ...settingsRef.current,
          modelProfiles: settingsRef.current.modelProfiles.filter(
            (p) => p.id !== id,
          ),
        });
        setEditingProfile(null);
      },
      "API profile deleted.",
    );
  const deleteModel = () => {
    if (!detail || modelDeletionBlocked) return;
    const model = detail;
    void action(
      "delete-model",
      async () => {
        const result = await api.deleteModel(model);
        adoptSettings(result.settings, false);
        setLibrary(result.models);
        setDetail(null);
        setConfirmModelDelete(false);
        for (const warning of result.warnings) notify(warning, true);
      },
      "Model deleted.",
    );
  };
  const saveConnections = async (patch: Partial<Pick<Settings, "apiPort" | "lanAccess" | "sshAccess">>) => {
    if (!native) throw new Error("Open the desktop app to change connection settings.");
    if (!settingsReady || pending.current.has("settings") || pending.current.has("service") || pending.current.has("runner"))
      throw new Error("Wait for the current provider or settings operation to finish.");
    pending.current.add("settings");
    setBusy(value => ({ ...value, settings: true }));
    try {
      await persist({ ...structuredClone(settingsRef.current), ...patch }, true);
      await refreshServices();
      void refresh();
    } finally {
      pending.current.delete("settings");
      setBusy(value => ({ ...value, settings: false }));
    }
  };
  const applyBootStartup = (enabled: boolean, migrationConfirmed = false) => action("service", async () => {
    const previousNetwork = enabled && platform === "mac" ? await api.tailscaleSetupStatus() : null;
    if (previousNetwork && !migrationConfirmed) {
      if (previousNetwork.tailscaleInstalled && previousNetwork.tailscaleIp && previousNetwork.tailscaleBeforeLogin !== true) {
        setConfirmMacTailscaleBoot(true);
        return;
      }
    }
    let failed = false;
    let failure: unknown;
    let result: SystemServiceStatus | undefined;
    try {
      result = await api.installSystemService(enabled);
      if (result) setServiceStatus(result);
    } catch (error) { failed = true; failure = error; }
    if (previousNetwork?.tailscaleIp) {
      const currentNetwork = await api.tailscaleSetupStatus().catch(() => null);
      migrateTailscaleSshHost(previousNetwork.tailscaleIp, currentNetwork?.tailscaleIp);
    }
    try {
      const updated = await api.getSettings();
      adoptSettings(updated, false, undefined, updated.runnerBeforeLogin);
    } catch (error) { if (!failed) throw error; }
    finally { await refreshServices(); }
    if (failed) throw failure;
    if (result?.warning) notify(result.warning, true);
    else notify(enabled ? "Boot startup enabled." : "Boot startup disabled.");
  });
  const profileForActive = profiles.find((p) => p.apiAlias === activeModel?.id);
  const context =
    declaredModelContext(activeModel?.contextSize) ??
    (profileForActive ? resolveModelContext(profileForActive, settings.contextSize, library.find((model) => model.path === profileForActive.modelPath)) : null);
  const runnerState = !native ? "Browser preview" : runner?.state || "Checking";
  const imageJob = snapshot?.runner.imageJob;
  const providerHasModel = runnerReady && (!!imageJob || !!snapshot?.models.some(model => ["loaded", "running"].includes(model.state)));
  const profilesPanel = (
              <div className="api-profiles-section" id="api-profiles">
                <Panel
                  title="API profiles"
                  icon="apiProfile"
                  subtitle="Enabled profiles are available in hChat and through the API."
                  action={
                    <Button
                      small
                      variant="primary"
                      icon="plus"
                      disabled={
                        !!profileReason() || (!availableModels.length && !availableImageModels.length)
                      }
                      disabledReason={
                        profileReason() || "Scan a complete target model first."
                      }
                      onClick={openProfilePicker}
                    >
                      Create profile
                    </Button>
                  }
                >
                  {profiles.length || imageProfiles.length ? (
                    <div className="table-wrap">
                      <table className="model-table">
                        <thead>
                          <tr>
                            <th>API alias</th>
                            <th>Context</th>
                            <th>Acceleration</th>
                            <th>Exposed</th>
                            <th />
                          </tr>
                        </thead>
                        <tbody>
                          {profiles.map((profile) => (
                            <tr key={profile.id}>
                              <td>
                                <div className="api-profile-identity">
                                  <strong className="model-title">{profile.apiAlias}</strong>
                                  <button className="icon-button copy-control" aria-label={`Copy profile ID ${profile.apiAlias}`}
                                    onClick={() => void copy(profile.apiAlias)}><Icon name="copy" /></button>
                                </div>
                                <div className="model-path">
                                  {profile.name}
                                </div>
                              </td>
                              <td>
                                {contextLabel(
                                  resolveModelContext(profile, settings.contextSize, library.find((model) => model.path === profile.modelPath)),
                                  isAutoContext(profile, settings.contextSize),
                                )}
                              </td>
                              <td>
                                {profile.draft
                                  ? `${draftMethodLabel(profile.draft.specType)}${profile.draft.embedded ? " (built in)" : ""} · ${profile.draft.draftMax}`
                                  : "Off"}
                              </td>
                              <td>
                                <Switch
                                  checked={profile.enabled}
                                  label={`Expose ${profile.apiAlias}`}
                                  disabled={!!profileReason(profile)}
                                  disabledReason={profileReason(profile)}
                                  onChange={() =>
                                    saveProfile({
                                      ...profile,
                                      enabled: !profile.enabled,
                                    })
                                  }
                                />
                              </td>
                              <td>
                                <div className="model-row-actions">
                                  <Button
                                    small
                                    icon="settings"
                                    disabled={!!profileEditorBlockedReason}
                                    disabledReason={profileEditorBlockedReason}
                                    onClick={() => setEditingProfile(profile)}
                                  >
                                    Edit
                                  </Button>
                                  <Button
                                    small
                                    icon="plus"
                                    disabled={!!profileReason()}
                                    disabledReason={profileReason()}
                                    onClick={() =>
                                      setEditingProfile({
                                        ...structuredClone(profile),
                                        id: crypto.randomUUID(),
                                        apiAlias: profile.apiAlias + "-copy",
                                        name: profile.name + " (copy)",
                                      })
                                    }
                                  >
                                    Duplicate
                                  </Button>
                                </div>
                              </td>
                            </tr>
                          ))}
                          {imageProfiles.map(profile => <tr key={profile.id}>
                            <td>
                              <div className="api-profile-identity">
                                <strong className="model-title">{profile.apiAlias}</strong>
                                <button className="icon-button copy-control" aria-label={`Copy profile ID ${profile.apiAlias}`}
                                  onClick={() => void copy(profile.apiAlias)}><Icon name="copy" /></button>
                              </div>
                              <div className="model-path">{profile.name} · Image generation</div>
                            </td>
                            <td>—</td>
                            <td>—</td>
                            <td><Switch checked={profile.enabled} label={`Expose ${profile.apiAlias}`}
                              disabled={!!profileReason() || (!profile.enabled && !availableImageModels.some(model => model.id === profile.imageModelId))}
                              disabledReason={profileReason() || "The image model is unavailable."}
                              onChange={() => saveImageProfile({...profile, enabled: !profile.enabled})}/></td>
                            <td><div className="model-row-actions">
                              <Button small icon="settings" disabled={!!profileEditorBlockedReason} disabledReason={profileEditorBlockedReason}
                                onClick={() => setEditingImageProfile(profile)}>Edit</Button>
                              <Button small icon="plus" disabled={!!profileReason()} disabledReason={profileReason()}
                                onClick={() => setEditingImageProfile({...profile, id: crypto.randomUUID(), apiAlias: `${profile.apiAlias.slice(0, 150)}-copy`, name: `${profile.name} (copy)`})}>Duplicate</Button>
                            </div></td>
                          </tr>)}
                        </tbody>
                      </table>
                    </div>
                  ) : (
                    <Empty icon="apiProfile" title="No API profiles">
                      Create a profile from a target model. Clients request
                      its alias; the provider loads its model and optional draft
                      automatically.
                    </Empty>
                  )}
                </Panel>
              </div>
  );
  return (
    <div className="app" data-platform={platform}>
      <FieldErrors />
      <DesktopSurface native={native} platform={platform} theme={appearanceTheme} resolvedTheme={resolvedTheme} />
      <header className="topbar" data-tauri-drag-region>
        <div className="section-controls" data-tauri-drag-region>
          <Tooltip content="Back"><button className="icon-button icon-control" aria-label="Back" disabled={historyIndex === 0} onClick={() => navigate(pageHistory[historyIndex - 1], historyIndex - 1)}><Icon name="arrowLeft" /></button></Tooltip>
          <Tooltip content="Forward"><button className="icon-button icon-control" aria-label="Forward" disabled={historyIndex >= pageHistory.length - 1} onClick={() => navigate(pageHistory[historyIndex + 1], historyIndex + 1)}><Icon name="arrowRight" /></button></Tooltip>
          {SIDEBAR_PAGES.includes(page) && <Tooltip content={sidebarOpen?"Hide sidebar":"Show sidebar"}>
            <button className="icon-control icon-button section-sidebar-toggle" aria-label={sidebarOpen?"Hide sidebar":"Show sidebar"} aria-expanded={sidebarOpen}
              onClick={()=>setSidebarOpen(value=>!value)}><Icon name={sidebarOpen?"panelLeftClose":"panelLeftOpen"}/></button>
          </Tooltip>}
          <DownloadPanel downloads={snapshot?.downloads||[]} ready={snapshot?snapshot.downloadQueueReady??true:!native} error={snapshot?.downloadQueueError} native={native} onNotify={notify} onRefresh={refresh}/>

        </div>
        <RunnerControls
          runner={runner} service={serviceStatus} models={snapshot?.models} native={native}
          busy={!!busy.runner} operation={runnerOperation}
          blockedReason={busy.service ? "The boot startup setting is changing."
            : busy.settings ? "Wait for the settings operation to finish."
            : !settingsReady ? "Settings are loading." : undefined}
          settings={settings} library={library} onRefresh={refresh} onNotify={notify}
          panelOpenRequest={manualPanelRequest}
          onManageProfiles={model => model ? createProfile(model) : navigate({page:"connections",section:"profiles"})}
        />
        <div className="window-controls-slot" data-tauri-drag-region><WindowControls native={native} platform={platform} onError={text => notify(text, true)} /></div>
      </header>
      <aside className="app-rail" aria-label="Application navigation">
        <nav className="rail-nav" aria-label="Main navigation">
          {NAV.map((item) => (
            <Tooltip content={item.label} side="right" key={item.id}>
              <button
                className={`icon-control rail-button ${page === item.id ? "active" : ""}`}
                onClick={() => openRailPage(item.id)}
                aria-label={item.label}
                aria-current={page === item.id ? "page" : undefined}
              >
                <Icon name={item.icon} selected={page === item.id} />
                {item.id === "agent" && <ActivityIndicator state={aggregateChatIndicator(chatIndicators)} badge />}
              </button>
            </Tooltip>
          ))}
        </nav>
        <div className="rail-bottom">
          <UpdaterButton />
          <Tooltip content="User manual" side="right">
            <button className={`icon-control rail-button ${page === "help" ? "active" : ""}`}
              onClick={() => openRailPage("help")} aria-label="User manual"
              aria-current={page === "help" ? "page" : undefined}>
              <Icon name="help" selected={page === "help"} />
            </button>
          </Tooltip>
          <Tooltip content="Settings" side="right">
            <button className={`icon-control rail-button ${page === "settings" ? "active" : ""}`}
              onClick={() => openRailPage("settings")} aria-label="Settings"
              aria-current={page === "settings" ? "page" : undefined}>
              <Icon name="settings" selected={page === "settings"} />
            </button>
          </Tooltip>
        </div>
      </aside>
      <main className="main">
        <div ref={criticalNoticesRef} className="critical-notices" aria-label="Important notices">
          <Presence show={desktopNeedsRestart} gap={10}><div className="notice warning critical-notice" role="alert"><Icon name="alert" /><div>The desktop process is out of date. Rebuild and restart hStudio.</div></div></Presence>
          <Presence show={!!error} gap={10}><div className="notice warning critical-notice" role="alert"><Icon name="alert" /><div>{error}</div><button className="icon-button icon-control" aria-label="Dismiss connection error" onClick={() => setError(null)}><Icon name="close" /></button></div></Presence>
          <Presence show={!!importantRunnerError} gap={10}><div className="notice warning critical-notice" role="alert">
            <Icon name="alert" />
            <div>{importantRunnerError}</div>
            <button className="icon-button icon-control" aria-label="Dismiss provider error" disabled={!!busy.dismissRunnerError} aria-busy={!!busy.dismissRunnerError}
              onClick={() => void action("dismissRunnerError", async () => {
                if (!importantRunnerError) return;
                await api.dismissRunnerError(importantRunnerError);
                setSnapshot(current => current && current.runner.error === importantRunnerError
                  ? {...current, runner: {...current.runner, error: null, state: current.runner.state === "error" ? "stopped" : current.runner.state}}
                  : current);
              })}><Icon name="close" /></button>
          </div></Presence>
        </div>
        <div key={page} ref={contentRef} data-page-motion={pageMotion} className={`content ${page === "agent" ? "content-agent" : page === "help" ? "content-manual" : ["library","integrations","connections","settings"].includes(page)?"content-workspace":"content-with-version"}`}>
          {!settingsReady ? <div className="app-loading" role="status"><Spinner /><span>Opening hStudio…</span></div> : <>
          {page === "help" && <Suspense fallback={<Empty title="Opening manual…" />}><UserManual sidebarOpen={sidebarOpen} selectedSection={location.section} onNavigateSection={section=>navigate({page:"help",section})} onOpenAction={openManualAction} unavailableActions={native?[]:["provider","sharing"]} appVersion={appVersion} /></Suspense>}
          {!native && (
            <Notice>
              Browser preview. Runtime controls, local files and telemetry
              require the desktop app.
            </Notice>
          )}
          {page === "overview" && (
            <>
              <PageHeading
                title="Home"
                description="Provider status, model activity and system utilization"
              />
              <div className="grid stats">
                <StatCard
                  label="Generation rate"
                  value={number(snapshot?.metrics.generationTokensPerSecond, 1)}
                  unit="tok/s"
                  icon="bolt"
                  foot="Average reported by llama.cpp"
                />
                {gpu?.usagePercent != null && <StatCard
                  label="GPU utilization"
                  value={number(gpu.usagePercent, 1)}
                  unit="%"
                  icon="gpu"
                  foot={gpu.name}
                  progress={gpu.usagePercent}
                  appProgress={gpu.hstudioUsagePercent}
                  appAttribution="Recent GPU engine activity attributed to hStudio and its model processes. Driver totals may use a different sampling interval."
                />}
                <StatCard
                  label="CPU utilization"
                  value={snapshot ? number(snapshot.system.cpuPercent, 1) : "—"}
                  unit="%"
                  icon="cpu"
                  foot={
                    snapshot?.system.cpuName || "Host telemetry unavailable"
                  }
                  progress={snapshot?.system.cpuPercent}
                  appProgress={snapshot?.system.hstudioCpuPercent}
                />
                <StatCard
                  label="Active slots"
                  value={snapshot ? number(processing.length) : "—"}
                  unit={snapshot ? `/ ${snapshot.slots.length}` : ""}
                  icon="activity"
                  foot="Inference requests across clients"
                />
              </div>
              <div className="dashboard-grid">
                <div>
                  <Panel
                    title="Provider"
                    icon="layers"
                    className="runner-panel"
                    action={
                      <Badge
                        tone={
                          runner?.state === "error"
                            ? "warning"
                            : runnerReady
                              ? providerHasModel ? "success" : "info"
                              : "neutral"
                        }
                      >
                        <span className={`dot ${runnerReady ? providerHasModel ? "" : "blue" : "gray"}`} />
                        {runnerState}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      <div className="runner-summary">
                        <div className="runner-model-icon">
                          <Icon name="layers" />
                        </div>
                        <div className="runner-model-copy">
                          <h3>{imageJob ? imageJob.modelName : loaded.length > 1 ? `${loaded.length} models ready` : activeModel?.name || (enabledProfiles.length ? "No model loaded" : "No profiles exposed")}</h3>
                          <p>
                            {imageJob ? `Generating · ${imageJob.width} × ${imageJob.height}` : loaded.length > 1 ? loaded.map(model=>model.name || model.id).join(" · ") : activeModel?.id ||
                              (enabledProfiles.length ? "Models load when a client requests an exposed API alias." : "Enable a profile in API access to make a model available.")}
                          </p>
                        </div>
                        {(imageJob || loaded.length > 0) && <Badge tone="success">{imageJob ? "Generating" : "Ready"}</Badge>}
                      </div>
                      <dl className="info-grid">
                        <div>
                          <dt>Engines</dt>
                          <dd>{snapshot?.imageRuntimeReady ? "llama.cpp · stable-diffusion.cpp" : "llama.cpp"}</dd>
                        </div>
                        <div>
                          <dt>
                            {imageJob ? "Output size" : activeModel
                              ? "Allocated context"
                              : "Default text context"}
                          </dt>
                          <dd>
                            {imageJob ? `${imageJob.width} × ${imageJob.height}` : activeModel
                              ? contextLabel(context)
                              : settings.contextSize === AUTO_CONTEXT ? AUTO_CONTEXT_LABEL
                                : settings.contextSize === 0 ? "Model limit" : contextLabel(declaredModelContext(settings.contextSize))}
                          </dd>
                        </div>
                        <div>
                          <dt>Local API</dt>
                          <dd>127.0.0.1:{settings.apiPort}</dd>
                        </div>
                      </dl>
                      <div className="runner-footer">
                        <span
                          className={`status-inline ${
                            runnerReady ? providerHasModel ? "success" : "info" : ""
                          }`}
                        >
                          <span
                            className={`dot ${runnerReady ? providerHasModel ? "" : "blue" : "gray"}`}
                          />
                          {runnerReady
                            ? `Listening${
                                runner?.pid ? ` · PID ${runner.pid}` : ""
                              }`
                            : running
                              ? runnerState
                              : "Stopped"}
                        </span>
                        <Button
                          small
                          icon="folder"
                          onClick={() => navigate({page:"connections",section:"profiles"})}
                        >
                          API profiles
                        </Button>
                      </div>
                    </div>
                  </Panel>
                  <RuntimeLog snapshot={snapshot}/>
                </div>
                <div className="stack">
                  <Panel
                    title="System resources"
                    icon="gpu"
                    action={
                      <Badge tone="neutral">
                        {snapshot?.system.os || "This computer"}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      <div className="utilization-section">
                        {memory.dedicated && <Meter
                          label="GPU VRAM"
                          appValue={memoryPercent(gpu?.hstudioMemoryBytes, memory.total)}
                          attribution={gpuMemoryAttributionDescription(gpu?.hstudioMemoryAccounting)}
                          value={memory.used != null && memory.total ? 100 * memory.used / memory.total : null}
                          right={memory.used != null && memory.total ? `${bytes(memory.used)} / ${bytes(memory.total)}` : "—"}
                        />}
                        <Meter
                          label={memory.unified ? "Unified memory" : "RAM"}
                          appValue={memoryPercent(snapshot?.system.hstudioMemoryBytes, snapshot?.system.memoryTotalBytes)}
                          attribution={memoryAttributionDescription(snapshot?.system.hstudioMemoryAccounting)}
                          value={
                            snapshot?.system.memoryTotalBytes
                              ? (100 * snapshot.system.memoryUsedBytes) /
                                snapshot.system.memoryTotalBytes
                              : null
                          }
                          right={
                            snapshot
                              ? `${bytes(
                                  snapshot.system.memoryUsedBytes,
                                )} / ${bytes(snapshot.system.memoryTotalBytes)}`
                              : "—"
                          }
                        />
                      </div>
                      <div className="metric-grid">
                        {gpu?.temperatureC != null && <div>
                          <span>GPU temperature</span>
                          <strong>
                            {number(gpu.temperatureC)} °C
                          </strong>
                        </div>}
                        <div>
                          <span>Power draw</span>
                          <strong className="power-metric-value">
                            {gpu?.powerWatts != null
                              ? `${number(gpu.powerWatts, 1)} W`
                              : (powerEnabled ?? (gpu?.powerAccess === "enabled")) || gpu?.powerAccess !== "required"
                                ? "—"
                                : null}
                            {gpu?.powerWatts == null && gpu?.powerAccess === "required" && !powerEnabled && (
                              <Button small icon="eye"
                                ariaLabel="Unlock power readings"
                                title="Unlock power readings"
                                onClick={() => { setPowerError(null); setPowerModal(true); }} />
                            )}
                          </strong>
                        </div>
                        <div>
                          <span>API latency</span>
                          <strong>
                            {runner?.latencyMs != null
                              ? `${number(runner.latencyMs)} ms`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>Prompt processing</span>
                          <strong>
                            {snapshot?.metrics.promptTokensPerSecond != null
                              ? `${number(
                                  snapshot.metrics.promptTokensPerSecond,
                                )} tok/s`
                              : "—"}
                          </strong>
                        </div>
                      </div>
                    </div>
                  </Panel>
                  <Panel title="API catalog" icon="folder">
                    <div className="panel-body">
                      <div className="catalog-summary">
                        <strong>{enabledProfiles.length}</strong>
                        <span>
                          enabled profiles · {library.length + imageModels.length} models
                        </span>
                      </div>
                      <p className="status-description">
                        Clients select an exposed profile alias. Text profiles configure
                        context and sampling. Image profiles select a generator.
                      </p>
                      <div className="inline-actions" style={{ marginTop: 18 }}>
                        <Button small onClick={() => navigate({page:"connections",section:"profiles"})}>
                          Manage profiles
                        </Button>
                        <Button small onClick={() => navigate({page:"connections",section:"guide"})}>
                          Client configuration
                        </Button>
                      </div>
                    </div>
                  </Panel>
                </div>
              </div>
            </>
          )}
          {page === "integrations" && <Suspense fallback={<div className="app-loading" role="status"><Spinner /><span>Opening extensions…</span></div>}><Integrations appVersion={appVersion} native={native} onNotify={notify} sidebarOpen={sidebarOpen}
            section={location.section==="skills"?"skills":"plugins"} onNavigate={({section})=>navigate({page:"integrations",section})}
            onCreate={kind => createChat(`Help me create a ${kind}`)}
            requestedCatalogId={requestedIntegration} onSetupRequestHandled={() => setRequestedIntegration(null)} /></Suspense>}
          {page === "library" && <Models native={native} sidebarOpen={sidebarOpen} models={library} imageModels={snapshot?.imageModels} imageRuntimeReady={snapshot?.imageRuntimeReady} imageBackends={snapshot?.imageBackends} imageGpuCount={snapshot?.imageGpuCount} settings={settings} system={snapshot?.system||null} runtimeReport={runtimeDevices.report}
            downloads={snapshot?.downloads||[]} downloadsReady={snapshot?snapshot.downloadQueueReady??true:!native} downloadError={snapshot?.downloadQueueError}
            onNotify={notify} onRefresh={refresh}
            foldersBusy={!!busy.settings} choosingFolder={choosingModelFolders} blockedReason={!native?nativeReason:configReason} onAddFolders={addFolders} onRemoveFolder={removeFolder}
            onCreateProfile={createProfile} onCreateImageProfile={createImageProfile} imageProfileReason={model => model.repairNeeded ? "Download this image model again." : profileReason()} profileReason={model=>chatProfileModelReason(model)||profileReason()} onDetails={model=>{setConfirmModelDelete(false);setDetail(model);}} onDelete={model=>{setModelSelection(model.id);setDetail(model);setConfirmModelDelete(true);}} deleteReason={model=>!native?nativeReason:configReason||downloadHistoryReason||modelDeletionReason(model,settings.modelProfiles,runner,ownerUnavailableReason)}
            selectedId={modelSelection} onNavigate={itemId=>setModelSelection(itemId)} appVersion={appVersion}/>}
          {page === "agent" && (
            <Suspense fallback={<div className="agent-loading" role="status">Opening chat…</div>}>
            <Harness internalProfileEditBlockedReason={profileEditorBlockedReason}
              newChatRequest={chatCreationRequest} onNewChatRequestHandled={id => setChatCreationRequest(current => current?.id === id ? null : current)}
              onEditInternalModel={alias => {
                if (profileEditorBlockedReason) return;
                if (alias.startsWith(IMAGE_PROFILE_PREFIX)) {
                  const profile = imageProfiles.find(item => item.apiAlias === alias.slice(IMAGE_PROFILE_PREFIX.length));
                  if (profile) setEditingImageProfile(profile);
                } else {
                  const profile = profiles.find(item => item.apiAlias === alias);
                  if (profile) setEditingProfile(profile);
                }
              }}
              runnerModels={snapshot?.models} imageModels={snapshot?.imageModels} imageRuntimeReady={snapshot?.imageRuntimeReady} deviceName={snapshot?.system.hostname} sidebarOpen={sidebarOpen} native={native} settings={settings} library={library} running={running} runner={snapshot?.runner} runnerService={serviceStatus} runnerOperation={runnerOperation}
              onRefreshRunner={refresh}
              runnerBusy={!!busy.runner || transitioning} onNotify={notify} onDiscover={() => navigate("library")} navigationSessionId={location.chatId} onNavigateSession={visitChat} />
            </Suspense>
          )}
          {page === "connections" && <div className="workspace">
            <aside className={`section-sidebar workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`} aria-label="API access" aria-hidden={!sidebarOpen} inert={!sidebarOpen}>
              <div className="section-sidebar-inner"><h2>API access</h2>
              <button aria-current={location.section !== "guide" ? "page" : undefined} onClick={() => navigate({page:"connections",section:"profiles"})}><Icon name="apiProfile"/><span>API profiles</span></button>
              <button aria-current={location.section === "guide" ? "page" : undefined} onClick={() => navigate({page:"connections",section:"guide"})}><Icon name="plug"/><span>How to connect</span></button></div>
            </aside>
            <div className="workspace-scroll" data-workspace-scroll="api-access">
            {location.section !== "guide" && <><PageHeading title="API profiles" description="Manage the models and inference settings exposed to harnesses"/>{profilesPanel}</>}
            <div hidden={location.section !== "guide"}>
            <Connections
              connectionMode={connectionMode}
              onConnectionModeChange={setConnectionMode}
              library={library}
              settings={settings}
              lanStatus={lanStatus}
              serverAddresses={serverAddresses}
              serverUsername={serverUsername}
              preferredAddress={preferredAddress}
              native={native}
              runnerRunning={running || transitioning}
              runtimeSettingsLocked={configurationLocked}
              busySaving={!!busy.settings || !!busy.service || !!busy.runner || !settingsReady}
              onError={text => notify(text, true)}
              onSaveLocalPort={apiPort => saveConnections({ apiPort })}
              onSaveConnection={saveConnections}
              onCopy={(text) => void copy(text)}
              onOpenLibrary={() => navigate({page:"connections",section:"profiles"})}
            />
            </div>
            <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>
            </div>
          </div>}
          {page === "settings" && (
            <SettingsWorkspace sidebarOpen={sidebarOpen} section={location.section} onNavigate={section => navigate({page:"settings",section})} appVersion={appVersion}
              floating={settingsDirty && (
                <div className="settings-save-bar surface-popover" role="status">
                  <div>
                    <strong>Unsaved changes</strong>
                    <p>Save to apply these settings.</p>
                  </div>
                  <div className="settings-save-actions">
                    <Button
                      small
                      variant="ghost"
                      disabled={!!busy.settings || !!busy.service}
                      disabledReason="Wait for the current settings operation to finish."
                      onClick={() => {
                        clearFieldError();
                        setSettingsDraft(structuredClone(settingsRef.current));
                        setSettingsSaveError(null);
                      }}
                    >
                      Cancel
                    </Button>
                    <Button
                      variant="primary"
                      icon="check"
                      busy={!!busy.settings}
                      disabled={!!settingsApplyReason}
                      disabledReason={settingsApplyReason}
                      validate
                      onClick={() => void saveSettings()}
                    >
                      Save changes
                    </Button>
                  </div>
                </div>
              )}
              notice={settingsSaveError && !pendingNavigation && (
                <div className="settings-save-error">
                  <Notice tone="warning">{settingsSaveError}</Notice>
                </div>
              )}>
                <SettingsSection id="preferences"><Panel title="App preferences" icon="settings">
                  <Setting title="Start page" description="Choose the page shown when you open hStudio.">
                    <Select aria-label="Start page" value={settingsDraft.startPage} fitContent
                      optionIcons={Object.fromEntries(NAV.map(item => [item.id, item.icon]))}
                      disabled={!settingsReady || !!busy.settings}
                      onChange={event => setSettingsDraft(value => ({...value, startPage: event.target.value as StartPage}))}>
                      {NAV.map(item => <option key={item.id} value={item.id}>{item.label}</option>)}
                    </Select>
                  </Setting>
                  <Setting title="Theme" description="Auto follows your device’s appearance.">
                    <Select aria-label="Theme" value={settingsDraft.theme} fitContent
                      disabled={!settingsReady || !!busy.settings}
                      onChange={event => setSettingsDraft(value => ({...value, theme: event.target.value as Settings["theme"]}))}>
                      <option value="system">Auto</option>
                      <option value="light">Light</option>
                      <option value="dark">Dark</option>
                    </Select>
                  </Setting>
                </Panel></SettingsSection>
                <SettingsSection id="startup"><Panel title="Desktop startup" icon="sun">
                  <div className="boot-startup-setting">
                  <Setting
                    title="Provider before login"
                    description="Install a system service to start the provider before desktop login. Turning this off removes the service and returns to the app-managed provider. Applies immediately and requires system approval."
                  >
                    <Switch
                      label="Provider before login"
                      checked={settings.runnerBeforeLogin}
                      disabled={!!bootStartupReason}
                      disabledReason={bootStartupReason}
                      onChange={() => void applyBootStartup(!settingsRef.current.runnerBeforeLogin)}
                    />
                  </Setting>
                  <BootLimitations native={native} revision={`${settings.runnerBeforeLogin}:${settings.modelProfiles.map(profile => `${profile.modelPath}:${profile.draft?.modelPath || ""}:${profile.projectorPath || ""}:${profile.lora?.modelPath || ""}`).join("|")}`} onNotify={notify} repairBlockedReason={bootStartupReason} onRepairStartup={() => applyBootStartup(true)}/>
                  {bootServiceIssue && (
                    <div className="startup-status-note">
                      <Notice tone="warning">
                        {bootServiceIssue}
                        {bootOwnerFailure && <div><Button small icon="settings" busy={!!busy.service}
                          disabled={!!bootStartupReason} disabledReason={bootStartupReason}
                          onClick={() => void applyBootStartup(true)}>Repair setup</Button></div>}
                      </Notice>
                    </div>
                  )}
                  </div>
                  {settings.runnerBeforeLogin && (
                    <p className="startup-managed-note">
                      Provider before login keeps the desktop startup options
                      below enabled. Turn it off to edit them.
                    </p>
                  )}
                  <Setting
                    title="Open the app at login"
                    description="Open the desktop app when you sign in."
                  >
                    <Switch
                      label="Open the app at login"
                      checked={
                        settings.runnerBeforeLogin || settingsDraft.appAutostart
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          appAutostart: !value.appAutostart,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!loginStartupReason ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Provider before login."
                            : loginStartupReason ||
                              "A startup setting is being applied."
                      }
                    />
                  </Setting>
                  <div
                    className={
                      !settings.runnerBeforeLogin && !settingsDraft.appAutostart
                        ? "dependent-setting is-disabled"
                        : "dependent-setting"
                    }
                  >
                    <Setting
                      title="Start in the system tray"
                      description="Hide the window at desktop login. A manual launch opens it."
                    >
                      <Switch
                        label="Start in the system tray"
                        checked={
                          settings.runnerBeforeLogin ||
                          (settingsDraft.appAutostart &&
                            settingsDraft.startMinimized)
                        }
                        onChange={() =>
                          setSettingsDraft((value) => ({
                            ...value,
                            startMinimized: !value.startMinimized,
                          }))
                        }
                        disabled={
                          !native ||
                          settings.runnerBeforeLogin ||
                          !settingsDraft.appAutostart ||
                          !!busy.settings ||
                          !!busy.service
                        }
                        disabledReason={
                          !native
                            ? nativeReason
                            : settings.runnerBeforeLogin
                              ? "Managed by Provider before login."
                              : !settingsDraft.appAutostart
                                ? "Enable Open the app at login first."
                                : "A startup setting is being applied."
                        }
                      />
                    </Setting>
                  </div>
                  <Setting
                    title="Start provider with app"
                    description="Start the same provider when the desktop app opens. Reuse it if it is already running."
                  >
                    <Switch
                      label="Start provider with app"
                      checked={
                        settings.runnerBeforeLogin ||
                        settingsDraft.runnerAutostart
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          runnerAutostart: !value.runnerAutostart,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Provider before login."
                            : "A startup setting is being applied."
                      }
                    />
                  </Setting>
                  <Setting
                    title="Keep running when the window closes"
                    description="Close the window to the tray while inference keeps running. Quit in the tray menu stops the provider and exits the app."
                  >
                    <Switch
                      label="Keep running when the window closes"
                      checked={
                        settings.runnerBeforeLogin || settingsDraft.closeToTray
                      }
                      onChange={() =>
                        setSettingsDraft((value) => ({
                          ...value,
                          closeToTray: !value.closeToTray,
                        }))
                      }
                      disabled={
                        !native ||
                        settings.runnerBeforeLogin ||
                        !!busy.settings ||
                        !!busy.service
                      }
                      disabledReason={
                        !native
                          ? nativeReason
                          : settings.runnerBeforeLogin
                            ? "Managed by Provider before login."
                            : "A startup setting is being applied."
                      }
                    />
                  </Setting>
                </Panel></SettingsSection>
                <SettingsSection id="chat-sharing"><Panel title="Chat sharing" icon="chatSharing">
                  <Setting title="Chat sharing" description="Enable LAN and Tailscale access to your chats from another device.">
                    <div className="remote-chat-setting-controls"><Button small disabled={!native || chatRemoteBusy} onClick={() => setChatRemoteOpen(true)}>Connection details</Button><Switch label="Chat sharing" checked={settings.remoteChat.enabled} disabled={!native || chatRemoteBusy} disabledReason={!native ? nativeReason : "Updating chat sharing."} onChange={() => void setChatSharing(!(settings.remoteChat.enabled)).catch((e) => notify(message(e), true))}/></div>
                  </Setting>
                </Panel></SettingsSection>
                <SettingsSection id="chat-instructions"><ChatPreferences section="instructions" value={settingsDraft.chat} onChange={chat => setSettingsDraft(value => ({...value,chat}))} disabled={!settingsReady || !!busy.settings} native={native} onManage={section => navigate({page:"integrations",section})}/></SettingsSection>
                <SettingsSection id="chat-tools"><ChatPreferences section="tools" value={settingsDraft.chat} onChange={chat => setSettingsDraft(value => ({...value,chat}))} disabled={!settingsReady || !!busy.settings} native={native} onManage={section => navigate({page:"integrations",section})}/></SettingsSection>
                <SettingsSection id="chat-search"><ChatPreferences section="search" value={settingsDraft.chat} onChange={chat => setSettingsDraft(value => ({...value,chat}))} disabled={!settingsReady || !!busy.settings} native={native} onManage={section => navigate({page:"integrations",section})}/></SettingsSection>
                <SettingsSection id="provider-defaults"><Panel title="Provider defaults" icon="cpu">
                  <div className="panel-body">
                    <div className="two-col-fields">
                      <Field
                        label="Text context"
                        help="Auto lets the runtime fit context to available memory. Profiles inherit this setting unless overridden. Model limit requests the full context supported by the model."
                      >
                          <ControlHint id="default-context" reason={inferenceReason("contextSize") || ""}>
                          <Select
                            id="default-context"
                            disabled={!!inferenceReason("contextSize")}
                            custom={{suffix: "tokens", min: 512, max: 2097152}}
                            value={settingsDraft.contextSize}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                contextSize: Number(e.target.value),
                              }))
                            }
                          >
                            <option value={AUTO_CONTEXT}>{AUTO_CONTEXT_LABEL}</option>
                            <option value={0}>Model limit</option>
                            {CONTEXT_PRESETS.map((n) => (
                              <option key={n} value={n}>
                                {n.toLocaleString()} tokens
                              </option>
                            ))}
                          </Select>
                        </ControlHint>
                      </Field>
                      <Field label="Maximum loaded text models" help="Text models can stay loaded together up to this limit. Available memory can still limit what fits; active requests are protected from capacity eviction.">
                        <ControlHint reason={configurationLocked ? "Stop the provider before changing its model capacity." : ""}>
                          <Select aria-label="Maximum loaded models" value={settingsDraft.maxLoadedModels} disabled={!native || configurationLocked}
                            custom={{suffix:"models", min:1, max:16}} onChange={event => setSettingsDraft(value => ({...value, maxLoadedModels:Number(event.target.value)}))}>
                            {[1,2,3,4,8,16].map(value => <option key={value} value={value}>{value} {value===1?"model":"models"}</option>)}
                          </Select>
                        </ControlHint>
                      </Field>
                      <Field
                        label="Unload idle text models"
                        help="Release text model weights and KV cache only after all inference work finishes, including reasoning. The next request reloads the model; the provider stays available."
                      >
                          <ControlHint id="model-idle-timeout" reason={inferenceReason("modelIdleTimeoutSeconds") || ""}>
                          <Select
                            id="model-idle-timeout"
                            disabled={!!inferenceReason("modelIdleTimeoutSeconds")}
                            custom={{prefix: "After", suffix: "seconds", min: 1, max: 86400}}
                            value={settingsDraft.modelIdleTimeoutSeconds}
                            onChange={(event) =>
                              setSettingsDraft((value) => ({
                                ...value,
                                modelIdleTimeoutSeconds: Number(
                                  event.target.value,
                                ),
                              }))
                            }
                          >
                            <option value={0}>Never</option>
                            <option value={30}>After 30 seconds</option>
                            <option value={60}>After 1 minute</option>
                            <option value={120}>After 2 minutes</option>
                            <option value={300}>After 5 minutes</option>
                            <option value={600}>After 10 minutes</option>
                            <option value={1800}>After 30 minutes</option>
                            <option value={3600}>After 1 hour</option>
                          </Select>
                        </ControlHint>
                      </Field>
                      <Field
                        label="Text GPU layers"
                        help="All allows offloading every layer. Auto lets the provider choose. Custom sets a maximum; 0 keeps layers on the CPU."
                      >
                          <ControlHint id="gpu-layers" reason={inferenceReason("gpuLayers") || ""}>
                          <GpuLayersSelect
                            id="gpu-layers"
                            disabled={!!inferenceReason("gpuLayers")}
                            value={settingsDraft.gpuLayers}
                            onChange={(value) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                gpuLayers: value,
                              }))
                            }
                          />
                        </ControlHint>
                      </Field>
                      <Field
                        label="Default device"
                        help="Selects the device for text and image inference. Each engine uses a compatible backend on the selected device. Auto chooses from the available devices."
                      >
                          <ControlHint id="default-device" reason={inferenceReason("device") || ""}>
                          <DeviceSelect
                            id="default-device"
                            configurationKey={runtimeDeviceKey}
                            report={runtimeDevices.report}
                            error={runtimeDevices.error}
                            disabled={!!inferenceReason("device")}
                            value={settingsDraft.device}
                            identities={settingsDraft.deviceIdentities}
                            onChange={(value, identities) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                device: value,
                                deviceIdentities: identities,
                              }))
                            }
                          />
                        </ControlHint>
                      </Field>
                    </div>
                    <AccelerationSettings {...accelerationControls} />
                  </div>
                  {runtimeTweaks.vulkanMemoryWorkaround && <Setting
                    title="Vulkan memory workaround"
                    description="Auto uses each engine’s default allocation policy. On forces the workaround; Off disables it."
                  >
                    <div className="runtime-policy-control">
                      {settingsDraft.vulkanMemoryWorkaround !== "auto" && <Badge>Auto recommended</Badge>}
                      <Select aria-label="Vulkan memory workaround" value={settingsDraft.vulkanMemoryWorkaround}
                        onChange={event => setSettingsDraft(value => ({...value, vulkanMemoryWorkaround: event.target.value as Settings["vulkanMemoryWorkaround"]}))}
                        disabled={!native || !!configReason || configurationLocked}>
                        <option value="auto">Auto</option><option value="on">On</option><option value="off">Off</option>
                      </Select>
                    </div>
                  </Setting>}
                  {runtimeTweaks.cudaLargerLaunchQueues && <Setting
                    title="Larger CUDA launch queues"
                    description="May improve text prompt processing across multiple NVIDIA GPUs."
                  >
                    <Switch
                      label="Larger CUDA launch queues"
                      checked={settingsDraft.cudaLargerLaunchQueues}
                      onChange={() => setSettingsDraft(s => ({...s, cudaLargerLaunchQueues: !s.cudaLargerLaunchQueues}))}
                      disabled={!native || !!configReason || configurationLocked}
                      disabledReason={!native ? nativeReason : configReason || "Stop the provider before changing its GPU runtime."}
                    />
                  </Setting>}
                </Panel></SettingsSection>
                <SettingsSection id="memory"><MemoryProtectionSettings settings={settingsDraft} system={snapshot?.system} onChange={setSettingsDraft}
                  disabledReason={!native ? nativeReason : configReason}
                  ramFitBlockedReason={memoryFitReason("ram")} vramFitBlockedReason={memoryFitReason("vram")}
                  modeBlockedReasons={memoryModeBlockedReasons} /></SettingsSection>
                <SettingsSection id="downloads"><Panel title="Model downloads" icon="download">
                  <div className="panel-body">
                    <Field
                      label="Download folder"
                      help="Verified model files are saved here."
                    >
                      <div className="form-row">
                        <input
                          id="download-folder"
                          className="text-input"
                          value={settingsDraft.downloadDirectory}
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              downloadDirectory: e.target.value,
                            }))
                          }
                        />
                        <Button
                          icon="folder"
                          busy={!!busy.directory}
                          disabled={!native}
                          disabledReason={nativeReason}
                          onClick={() =>
                            void action("directory", async () => {
                              const paths = await api.chooseDirectories();
                              if (paths[0])
                                setSettingsDraft((s) => ({
                                  ...s,
                                  downloadDirectory: paths[0],
                                }));
                            })
                          }
                        >
                          Browse
                        </Button>
                      </div>
                    </Field>
                  </div>
                </Panel></SettingsSection>
                <SettingsSection id="updates">{native && !import.meta.env.DEV ? <UpdateSettings /> : <Panel title="App updates" icon="download"><div className="panel-body"><p className="status-description">Installed builds check for app updates automatically.</p></div></Panel>}</SettingsSection>
            </SettingsWorkspace>
          )}
          {!SIDEBAR_PAGES.includes(page) && <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>}
          </>}
        </div>
      </main>
      <div className="toast-stack" aria-live="polite">
        <PresenceList items={toasts} gap={9}>{(t) => (
          <div key={t.id} className={`toast surface-popover ${t.error ? "error" : ""}`}>
            <Icon name={t.error ? "alert" : "check"} />
            <span>{t.text}</span>
            <button
              aria-label="Dismiss notification"
              onClick={() => setToasts((v) => v.filter((x) => x.id !== t.id))}
            >
              <Icon name="close" />
            </button>
          </div>
        )}</PresenceList>
      </div>
      <AccelerationStartupPrompt {...accelerationControls}
        open={acceleration.promptOpen} onClose={acceleration.closePrompt}
        dontAskAgain={acceleration.dontAskAgain} onDontAskAgainChange={acceleration.changePreference} />
      {confirmAccelerationRestart && <Modal title="Restart the provider?"
        description="Restart to use the downloaded GPU components."
        onClose={() => setConfirmAccelerationRestart(false)}
        footer={<><Button onClick={() => setConfirmAccelerationRestart(false)}>Cancel</Button>
          <Button variant="primary" disabled={!running || transitioning || !!busy.runner || !!configReason || !acceleration.status?.restartRequired}
            onClick={() => {
              setConfirmAccelerationRestart(false);
              void action("runner", async () => {
                await api.stopRunner();
                setRunnerOperation("starting");
                await api.startRunner();
                await acceleration.refresh();
              }, "Provider restarted.");
            }}>Restart provider</Button></>}>
        <p className="guard-description">{activeModel ? `${activeModel.name || activeModel.id} is currently running. ` : ""}Restarting the provider interrupts any generations in progress.</p>
      </Modal>}
      {aboutOpen && <AboutModal version={appVersion} onClose={() => setAboutOpen(false)}/>}
      {powerModal && <Modal className="permission-dialog power-access-dialog" title="Power readings" description="The standard GPU power reading is unavailable. A fallback sampler requires administrator permission." onClose={() => { if (!powerBusy) setPowerModal(false); }} footer={<Button variant="primary" busy={powerBusy} onClick={async () => {
        setPowerBusy(true); setPowerError(null);
        try { const enabled = !(powerEnabled ?? (gpu?.powerAccess === "enabled")); await api.setPowerAccess(enabled); setPowerEnabled(enabled); setPowerModal(false); }
        catch (e) { setPowerError(message(e)); }
        finally { setPowerBusy(false); }
      }}>{(powerEnabled ?? (gpu?.powerAccess === "enabled")) ? "Remove access" : "Unlock power readings"}</Button>}>
        <p>The fallback sampler reads GPU power every 10 seconds and remains available after restarting your Mac. Permission is requested once. Your password is handled by macOS and is never saved by hStudio.</p>
        <p>You can remove the sampler here. Power readings are estimates and depend on hardware support.</p>
        {powerError && <Notice tone="danger">{powerError}</Notice>}
      </Modal>}
      {confirmMacTailscaleBoot && <TailscaleBeforeLoginDialog
        onClose={() => setConfirmMacTailscaleBoot(false)}
        onContinue={() => { setConfirmMacTailscaleBoot(false); void applyBootStartup(true, true); }}/>}
      {pendingNavigation && (
        <Modal
          title="Save your settings?"
          description="You have unsaved changes. Save or discard them before leaving Settings."
          onClose={() => {
            pendingChatCreation.current = null;
            pendingNavigationRef.current = null;
            historyTarget.current = null;
            setPendingNavigation(null);
          }}
          footer={
            <>
              <Button
                disabled={!!busy.settings}
                onClick={() => {
                  clearFieldError();
                  setSettingsDraft(structuredClone(settingsRef.current));
                  setSettingsSaveError(null);
                  showPage(pendingNavigation);
                }}
              >
                Discard changes
              </Button>
              <Button
                variant="primary"
                busy={!!busy.settings}
                disabled={!!settingsApplyReason}
                disabledReason={settingsApplyReason}
                validate
                onClick={() => void saveSettings(pendingNavigation)}
              >
                Save changes
              </Button>
            </>
          }
        >
          <p className="guard-description">
            Close this dialog to keep editing your settings.
          </p>
          {settingsSaveError && (
            <Notice tone="warning">{settingsSaveError}</Notice>
          )}
        </Modal>
      )}
      {creatingProfile && (
        <Modal
          title="Create API profile"
          description="Select a target model. The profile supplies the alias exposed to clients."
          onClose={() => setCreatingProfile(false)}
          footer={
            <>
              <Button onClick={() => setCreatingProfile(false)}>Cancel</Button>
              <Button
                variant="primary"
                icon="plus"
                disabled={!profileModelPath}
                onClick={() => {
                  const model = availableModels.find(
                    (model) => model.path === profileModelPath,
                  );
                  if (model) createProfile(model);
                  else if (profileModelPath.startsWith(IMAGE_PROFILE_PREFIX)) {
                    const image = availableImageModels.find(item => item.id === profileModelPath.slice(IMAGE_PROFILE_PREFIX.length));
                    if (image) createImageProfile(image);
                  }
                }}
              >
                Continue
              </Button>
            </>
          }
        >
          <Field label="Target model">
            <Select
              id="target-model"
              value={profileModelPath}
              onChange={(event) => setProfileModelPath(event.target.value)}
            >
              <option value="" disabled>
                Select a model…
              </option>
              {availableModels.map((model) => (
                <option key={model.path} value={model.path}>
                  {model.name} · {model.quantization || "GGUF"}
                </option>
              ))}
              {availableImageModels.map(model => <option key={model.id} value={IMAGE_PROFILE_PREFIX + model.id}>
                {model.name} · Image
              </option>)}
            </Select>
          </Field>
        </Modal>
      )}
      {editingProfile && (
        <ProfileEditor
          key={editingProfile.id}
          profile={editingProfile}
          settings={settings}
          library={library}
          hardware={snapshot?.system ?? null}
          runtimeReport={runtimeDevices.report}
          downloadQueueReady={snapshot?.downloadQueueReady ?? true}
          busy={!!busy.settings}
          saveBlockedReason={draft => !native ? nativeReason : configReason || profileUpdateReason(profiles.find(p => p.id === editingProfile.id), draft, runner, ownerUnavailableReason)}
          deleteBlockedReason={profileReason(profiles.find(p => p.id === editingProfile.id))}
          onSave={saveProfile}
          onDelete={
            profiles.some((p) => p.id === editingProfile.id)
              ? () => deleteProfile(editingProfile.id)
              : undefined
          }
          onClose={() => setEditingProfile(null)}
        />
      )}{" "}
      {editingImageProfile && <ImageProfileEditor key={editingImageProfile.id} profile={editingImageProfile}
        model={imageModels.find(model => model.id === editingImageProfile.imageModelId)}
        busy={!!busy.settings} blockedReason={profileReason()}
        aliasTaken={alias => [...profiles, ...imageProfiles].some(item => item.id !== editingImageProfile.id && item.apiAlias === alias)}
        onSave={saveImageProfile} onDelete={imageProfiles.some(item => item.id === editingImageProfile.id)
          ? () => deleteImageProfile(editingImageProfile.id) : undefined}
        onClose={() => setEditingImageProfile(null)}/>}
      {chatRemoteOpen && <RemoteChatDialog deviceName={snapshot?.system.hostname} initialSection={chatRemoteSection} onSectionChange={setChatRemoteSection} onClose={() => setChatRemoteOpen(false)} onEnabledChange={setChatSharing} onNotify={notify}/>}
      {detail && (
        <Modal
          title={detail.name}
          description="Model metadata"
          headerDetails={<ModelCapabilityList capabilities={localModelCapabilities(detail,
            hasConfiguredVision(detail.path, profiles, library))} labels />}
          onClose={() => {
            if (!busy["delete-model"]) {
              setDetail(null);
              setModelSelection(undefined);
              setConfirmModelDelete(false);
            }
          }}
          footer={
            <>
              {confirmModelDelete ? (
                <>
                  <Button
                    disabled={!!busy["delete-model"]}
                    onClick={() => setConfirmModelDelete(false)}
                  >
                    Cancel
                  </Button>
                  <Button
                    variant="danger"
                    icon="trash"
                    busy={!!busy["delete-model"]}
                    disabled={!!modelDeletionBlocked}
                    disabledReason={modelDeletionBlocked}
                    onClick={deleteModel}
                  >
                    Delete permanently
                  </Button>
                </>
              ) : (
                <>
                  <Button
                    variant="danger"
                    icon="trash"
                    disabled={!!modelDeletionBlocked}
                    disabledReason={modelDeletionBlocked}
                    onClick={() => setConfirmModelDelete(true)}
                  >
                    Delete model
                  </Button>
                  <Button
                    onClick={() => {
                      setDetail(null);
                      setModelSelection(undefined);
                      setConfirmModelDelete(false);
                    }}
                  >
                    Done
                  </Button>
                </>
              )}
            </>
          }
        >
          {confirmModelDelete && (
            <Notice tone="warning" icon="alert">
              Delete this model file
              {detail.split ? " and all of its GGUF shards" : ""} permanently?
              API profiles that use it as a main model, vision projector,
              draft, or LoRA adapter will also be removed. This cannot be undone.
            </Notice>
          )}
          <dl className="model-detail-grid">
            <div>
              <dt>Quantization</dt>
              <dd>{detail.quantization || "Not available"}</dd>
            </div>
            <div>
              <dt>Size</dt>
              <dd>{bytes(detail.sizeBytes)}</dd>
            </div>
            <div>
              <dt>Architecture</dt>
              <dd>{detail.architecture || "Not available"}</dd>
            </div>
            <div>
              <dt>Model maximum context</dt>
              <dd>
                {detail.contextLength
                  ? number(detail.contextLength)
                  : "Not available"}
              </dd>
            </div>
            <div className="wide">
              <dt>Path</dt>
              <dd>{detail.path}</dd>
            </div>
            <div className="wide">
              <dt>API profiles</dt>
              <dd>
                {profiles
                  .filter(
                    (p) =>
                      p.modelPath === detail.path ||
                      p.draft?.modelPath === detail.path ||
                      p.projectorPath === detail.path ||
                      p.lora?.modelPath === detail.path,
                  )
                  .map(
                    (p) =>
                      p.apiAlias +
                      (p.draft?.modelPath === detail.path ? " (draft)" : "") +
                      (p.projectorPath === detail.path ? " (vision projector)" : "") +
                      (p.lora?.modelPath === detail.path ? " (LoRA adapter)" : ""),
                  )
                  .join(", ") || "None"}
              </dd>
            </div>
          </dl>
          {detail.error && <Notice tone="warning">{detail.error}</Notice>}
        </Modal>
      )}
    </div>
  );
}
function Meter({
  label,
  value,
  right,
  appValue,
  attribution,
}: {
  label: string;
  value: number | null | undefined;
  right: string;
  appValue?: number | null;
  attribution?: string;
}) {
  return (
    <div>
      <div className="meter-line">
        <span>{label}</span>
        <strong>{right}</strong>
      </div>
      <ResourceBar label={label} value={value} appValue={appValue} attribution={attribution} />
    </div>
  );
}
