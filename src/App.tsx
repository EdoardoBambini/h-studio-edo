import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, DEFAULT_SETTINGS, isNative } from "./lib/bridge";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  ModelProfile,
  RemoteAccessStatus,
  RemoteHealthCheck,
  SystemServiceStatus,
} from "./lib/types";
import { Icon, type IconName } from "./icons";
import {
  Badge,
  Button,
  ControlHint,
  Empty,
  Field,
  LockedSection,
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
  relativeTime,
} from "./ui";
import { Connections } from "./Connections";
import { Sessions } from "./Sessions";
import { Discover } from "./Discover";
import { ProfileEditor, newProfile, CONTEXT_PRESETS } from "./ProfileEditor";
import { RunnerControls } from "./RunnerControls";
import { DesktopSurface, desktopPlatform, WindowControls } from "./DesktopChrome";
import { resolveModelContext, contextLabel, declaredModelContext } from "./lib/modelContext";
import {
  bootStartupBlockedReason,
  DESKTOP_STARTUP_FIELDS as STARTUP_FIELDS,
  hasDesktopStartupDraft,
  runnerControlState,
} from "./lib/runnerControls";
import { serviceRemovalAllowsDesktopRunner } from "./lib/serviceRemoval";
import { memoryPresentation } from "./lib/memory";
import { Presence, PresenceList } from "./Presence";
import { MemoryProtectionSettings } from "./MemoryProtectionSettings";
import { RemoteChatDialog } from "./RemoteChatDialog";
import { FieldErrors, reportFieldError, clearFieldError } from "./FieldErrors";
import { UpdaterButton, UpdateSettings } from "./UpdaterButton";
import "./styles.css";
import "./runner-controls.css";

const Harness = lazy(() => import("./Harness").then(module => ({default: module.Harness})));
type Page =
  | "overview"
  | "agent"
  | "library"
  | "discover"
  | "sessions"
  | "connections"
  | "settings";
type Toast = { id: number; text: string; error: boolean };
const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "overview", label: "Home", icon: "home" },
  { id: "agent", label: "Agent", icon: "message" },
  { id: "library", label: "Models", icon: "layers" },
  { id: "discover", label: "Discover", icon: "compass" },
  { id: "sessions", label: "Activity", icon: "activity" },
  { id: "connections", label: "Connect", icon: "plug" },
];
const PAGE_ORDER: Page[] = [...NAV.map(item => item.id), "settings"];
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
function normalizedSettings(value: Settings): Settings {
  return {
    ...DEFAULT_SETTINGS,
    ...value,
    modelProfiles: value.modelProfiles || [],
    remoteAccess: { ...DEFAULT_SETTINGS.remoteAccess, ...value.remoteAccess },
    lanAccess: { ...DEFAULT_SETTINGS.lanAccess, ...value.lanAccess },
    remoteChat: { ...DEFAULT_SETTINGS.remoteChat, ...value.remoteChat },
  };
}
export default function App() {
  const native = isNative();
  const platform = desktopPlatform(typeof navigator === "undefined" ? "" : navigator.userAgent);
  const contentRef = useRef<HTMLDivElement>(null);
  const criticalNoticesRef = useRef<HTMLDivElement>(null);
  const [powerModal, setPowerModal] = useState(false);
  const [powerBusy, setPowerBusy] = useState(false);
  const [powerError, setPowerError] = useState<string | null>(null);
  const [powerEnabled, setPowerEnabled] = useState<boolean | null>(null);
  const [agentSidebarOpen, setAgentSidebarOpen] = useState(true);
  const [chatRemoteOpen, setChatRemoteOpen] = useState(false);
  const [chatRemoteSection,setChatRemoteSection]=useState<"lan"|"tailscale">("lan");
  const [chatRemoteBusy, setChatRemoteBusy] = useState(false);
  const [serverAddresses, setServerAddresses] = useState<string[]>([]);
  const [serverUsername, setServerUsername] = useState<string | undefined>();
  const [preferredAddress, setPreferredAddress] = useState<string | undefined>();
  const [page, setPage] = useState<Page>("overview");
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
  const pendingNavigationRef = useRef<Page | null>(null);
  const [pendingNavigation, setPendingNavigation] = useState<Page | null>(null);
  pendingNavigationRef.current = pendingNavigation;
  const [settingsSaveError, setSettingsSaveError] = useState<string | null>(
    null,
  );
  const [creatingProfile, setCreatingProfile] = useState(false);
  const [profileModelPath, setProfileModelPath] = useState("");
  const [settingsReady, setSettingsReady] = useState(!native);
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [runnerOperation, setRunnerOperation] = useState<"starting" | "stopping" | null>(null);
  const pending = useRef(new Set<string>());
  const snapshotPending = useRef(false);
  const serviceStatusRequest = useRef(0);
  const healthEpoch = useRef(0);
  const [error, setError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const safetyStopNotified = useRef(false);
  const [memorySettingsRequested, setMemorySettingsRequested] = useState(false);
  const [library, setLibrary] = useState<ScannedModel[]>([]);
  const [filter, setFilter] = useState("");
  const [detail, setDetail] = useState<ScannedModel | null>(null);
  const [confirmModelDelete, setConfirmModelDelete] = useState(false);
  const [editingProfile, setEditingProfile] = useState<ModelProfile | null>(
    null,
  );
  const [remoteStatus, setRemoteStatus] = useState<RemoteAccessStatus | null>(
    null,
  );
  const automaticHealthSignatures = useRef<
    Partial<Record<"https", string>>
  >({});
  const [accessHealth, setAccessHealth] = useState<
    Partial<Record<"https", RemoteHealthCheck>>
  >({});
  const [serviceStatus, setServiceStatus] =
    useState<SystemServiceStatus | null>(null);
  const [serviceStatusChecking, setServiceStatusChecking] = useState(native);
  const [serviceStatusError, setServiceStatusError] = useState<string | null>(
    null,
  );
  const [confirmServiceRemoval, setConfirmServiceRemoval] = useState(false);
  const [serviceRemoving, setServiceRemoving] = useState(false);
  const [serviceRemovalError, setServiceRemovalError] = useState<string | null>(null);
  const notify = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, text, error }]);
    window.setTimeout(
      () => setToasts((t) => t.filter((x) => x.id !== id)),
      6500,
    );
  }, []);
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
  const setChatSharing = async (enabled: boolean,transport: "lan" | "tailscale" = "lan") => {
    if (pending.current.has("settings") || pending.current.has("chat-sharing")) throw new Error("Wait for the settings update to finish.");
    pending.current.add("chat-sharing");
    setChatRemoteBusy(true);
    try {
      const status = transport === "tailscale" ? await api.setChatTailscaleEnabled(enabled) : await api.setChatRemoteEnabled(enabled);
      const remoteChat = {enabled: status.enabled, tailscaleEnabled:status.tailscaleEnabled,port: status.port};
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
      api.getRemoteAccess().then((value) => {
        if (request === serviceStatusRequest.current) setRemoteStatus(value);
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
  const uninstallService = async () => {
    if (
      JSON.stringify(settingsDraftRef.current) !== JSON.stringify(settingsRef.current) ||
      ["runner", "service", "settings"].some((key) => pending.current.has(key))
    ) return;
    pending.current.add("service");
    setBusy((value) => ({ ...value, service: true }));
    setServiceRemoving(true);
    setServiceRemovalError(null);
    ++serviceStatusRequest.current;
    setServiceStatusChecking(false);
    try {
      const status = await api.uninstallRunnerService();
      if (!serviceRemovalAllowsDesktopRunner(status))
        throw new Error(status.reason || status.warning || "The provider service is still installed. Try again.");
      let warning = status.warning || null;
      try {
        const updated = await api.getSettings();
        adoptSettings(updated, true);
      } catch (error) {
        warning = [
          warning,
          `The service was removed, but saved settings could not be refreshed: ${message(error)}`,
        ].filter(Boolean).join(" ");
      }
      ++serviceStatusRequest.current;
      setServiceStatus(status);
      setServiceStatusError(null);
      if (warning) notify(warning, true);
      setConfirmServiceRemoval(false);
      setDetail(null);
      setConfirmModelDelete(false);
      setEditingProfile(null);
      setCreatingProfile(false);
      healthEpoch.current++;
      automaticHealthSignatures.current = {};
      setAccessHealth({});
      void refresh();
    } catch (error) {
      setServiceRemovalError(message(error));
      void refresh();
    } finally {
      pending.current.delete("service");
      setBusy((value) => ({ ...value, service: false }));
      setServiceRemoving(false);
    }
  };
  useEffect(() => {
    if (!native) return;
    let active = true;
    api
      .getSettings()
      .then((s) => {
        if (active) {
          adoptSettings(s, true);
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
      healthEpoch.current++;
      automaticHealthSignatures.current = {};
      setAccessHealth({});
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
      notify("Copied to clipboard.");
    } catch {
      notify("Clipboard unavailable. Select and copy the text manually.", true);
    }
  };
  const runner = snapshot?.runner;
  const memorySafetyReason = runner?.safetyStopped ? runner.error || null : null;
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
  useEffect(() => {
    const stopped = !!runner?.safetyStopped;
    if (stopped && !safetyStopNotified.current && memorySafetyReason)
      notify(memorySafetyReason, true);
    safetyStopNotified.current = stopped;
  }, [runner?.safetyStopped, memorySafetyReason, notify]);
  const { running, runnerReady, transitioning } = runnerControlState(
    runner,
    serviceStatus,
  );
  const runtimeLocked = running || transitioning || !!busy.runner || !!busy.service;
  useEffect(() => {
    healthEpoch.current++;
    automaticHealthSignatures.current = {};
    setAccessHealth({});
    void refreshServices();
  }, [running, runner?.pid, refreshServices]);
  const loaded =
    snapshot?.models.filter((m) => ["loaded", "running"].includes(m.state)) ||
    [];
  const activeModel = loaded[0];
  const gpu = snapshot?.system.gpu;
  const memory = memoryPresentation(snapshot?.system);
  const profiles = settings.modelProfiles;
  const enabledProfiles = profiles.filter((p) => p.enabled);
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
    : busy.settings
      ? "A settings operation is in progress."
      : undefined;
  const serviceRemovalBlocked = settingsDirty
    ? "Save or cancel your unsaved settings before uninstalling the provider service."
    : !settingsReady
      ? "Settings are loading."
      : running
        ? "Stop the provider before removing its system service."
      : transitioning || !!busy.runner || !!busy.service || !!busy.settings
        ? "Wait for the current provider or settings operation to finish."
        : undefined;
  const downloadHistoryReason = snapshot?.downloadQueueError
    ? `Download history could not be loaded: ${snapshot.downloadQueueError}`
    : snapshot?.downloadQueueReady === false
      ? "Wait for the download history to finish loading before deleting model files."
      : undefined;
  const modelDeletionBlocked = !native
    ? "Model deletion requires the desktop app."
    : runtimeLocked
      ? "Stop the provider before deleting model files."
      : downloadHistoryReason;
  const [pageHistory, setPageHistory] = useState<Page[]>(["overview"]);
  const [historyIndex, setHistoryIndex] = useState(0);
  const historyTarget = useRef<number | null>(null);
  const showPage = (next: Page) => {
    if (next !== page)
      setPageMotion(PAGE_ORDER.indexOf(next) > PAGE_ORDER.indexOf(page) ? "up" : "down");
    if (historyTarget.current !== null) {
      setHistoryIndex(historyTarget.current);
      historyTarget.current = null;
    } else if (next !== page) {
      setPageHistory(current => [...current.slice(0, historyIndex + 1), next]);
      setHistoryIndex(historyIndex + 1);
    }
    setPage(next);
    pendingNavigationRef.current = null;
    setPendingNavigation(null);
    contentRef.current?.scrollTo(0, 0);
  };
  const navigate = (next: Page, target: number | null = null) => {
    historyTarget.current = target;
    if (next === page) return;
    if (page === "settings" && settingsDirty) {
      setSettingsSaveError(null);
      pendingNavigationRef.current = next;
      setPendingNavigation(next);
      return;
    }
    showPage(next);
  };
  useEffect(() => {
    if (!memorySettingsRequested || page !== "settings" || !settingsReady || settingsDirty)
      return;
    const frame = window.requestAnimationFrame(() => {
      const control = document.getElementById("vram-memory-reserve") || document.getElementById("system-memory-reserve");
      if (!control) return;
      control.closest(".panel")?.scrollIntoView({
        block: "center",
        behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
      });
      control.focus({ preventScroll: true });
      setMemorySettingsRequested(false);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [memorySettingsRequested, page, settingsReady, settingsDirty]);
  const saveSettings = async (destination?: Page) => {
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
      setPendingNavigation(null);
      reportFieldError("gpu-layers", "Use all, auto or a non-negative number of layers."); return;
    }
    const submitted = {
      ...structuredClone(settingsDraftRef.current),
      runnerBeforeLogin: settingsRef.current.runnerBeforeLogin,
      remoteChat: settingsRef.current.remoteChat,
    };
    const previous = settingsRef.current;
    pending.current.add("settings");
    setBusy((value) => ({ ...value, settings: true }));
    setSettingsSaveError(null);
    try {
      const saved = await persist(submitted, true);
      void refreshServices();
      void refresh();
      notify("Settings saved.");
      setAccessHealth((current) => {
        const next = { ...current };
        if (
          JSON.stringify(previous.remoteAccess) !==
          JSON.stringify(saved.remoteAccess)
        )
          delete next.https;
        return next;
      });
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
    (model) => !model.isAuxiliary && !model.error,
  );
  const createProfile = (model: ScannedModel) => {
    const profile = newProfile(model, settings.contextSize);
    let suffix = 2;
    while (profiles.some((existing) => existing.apiAlias === profile.apiAlias))
      profile.apiAlias = `${model.id}-${suffix++}`;
    setCreatingProfile(false);
    setEditingProfile(profile);
  };
  const openProfilePicker = () => {
    setProfileModelPath(availableModels[0]?.path || "");
    setCreatingProfile(true);
  };
  const runnerAction = () =>
    void action(
      "runner",
      () => (running ? api.stopRunner() : api.startRunner()),
      running ? "Provider stopped." : "Provider started.",
    );
  const unlock = (
    <Button
      icon="stop"
      busy={!!busy.runner}
      disabled={transitioning || !!busy.service}
      disabledReason={
        transitioning
          ? "The provider is changing state."
          : "The boot startup setting is changing."
      }
      onClick={() =>
        void action("runner", () => api.stopRunner(), "Provider stopped.")
      }
    >
      Stop provider to edit
    </Button>
  );
  const lockProps = {
    locked: runtimeLocked,
    title: busy.service
      ? "Boot startup is changing"
      : "Provider configuration is locked",
    reason: busy.service
      ? "Wait for the boot startup update to finish. Other app sections remain available."
      : "Stop the provider before changing model files, API profiles or inference settings.",
    action: busy.service ? undefined : unlock,
  };
  const addFolders = () =>
    void action("settings", async () => {
      const paths = await api.chooseDirectories();
      if (!paths.length) return;
      await persist({
        ...settingsRef.current,
        modelDirectories: [
          ...new Set([...settingsRef.current.modelDirectories, ...paths]),
        ],
      });
      setLibrary(await api.scanModels());
    });
  const removeFolder = (path: string) =>
    void action("settings", async () => {
      await persist({
        ...settingsRef.current,
        modelDirectories: settingsRef.current.modelDirectories.filter(
          (p) => p !== path,
        ),
      });
      setLibrary(await api.scanModels());
    });
  const saveProfile = (profile: ModelProfile) =>
    void action(
      "settings",
      async () => {
        const current = settingsRef.current;
        const next = current.modelProfiles.some((p) => p.id === profile.id)
          ? current.modelProfiles.map((p) =>
              p.id === profile.id ? profile : p,
            )
          : [...current.modelProfiles, profile];
        await persist({ ...current, modelProfiles: next });
        setEditingProfile(null);
      },
      "API profile saved.",
    );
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
  const checkAccess = (transport: "https") =>
    void action(
      "healthHttps",
      async () => {
        const key = "remoteAccess";
        const signature = JSON.stringify(settingsRef.current[key]);
        const epoch = healthEpoch.current;
        const result = await api.checkRemoteAccess(transport);
        if (
          epoch === healthEpoch.current &&
          !pending.current.has("runner") &&
          signature === JSON.stringify(settingsRef.current[key])
        )
          setAccessHealth((current) => ({ ...current, [transport]: result }));
      },
    );
  useEffect(() => {
    if (!running) {
      automaticHealthSignatures.current = {};
      return;
    }
    if (!native || page !== "connections" || busy.runner) return;
    const endpoints = [
      {
        transport: "https" as const,
        enabled:
          settings.remoteAccess.enabled,
        live: remoteStatus?.running,
        config: settings.remoteAccess,
      },
    ];
    for (const endpoint of endpoints) {
      if (!endpoint.enabled || !endpoint.live) continue;
      if (
        pending.current.has(
          "healthHttps",
        )
      )
        continue;
      const signature = JSON.stringify(endpoint.config);
      if (automaticHealthSignatures.current[endpoint.transport] === signature)
        continue;
      automaticHealthSignatures.current[endpoint.transport] = signature;
      checkAccess(endpoint.transport);
    }
  }, [
    native,
    page,
    running,
    settings.remoteAccess,
    remoteStatus?.running,
    busy.healthHttps,
    busy.runner,
  ]);
  const saveConnections = async (patch: Partial<Pick<Settings, "remoteAccess" | "apiPort" | "lanAccess">>) => {
    if (!native) throw new Error("Open the desktop app to change connection settings.");
    if (!settingsReady || pending.current.has("settings") || pending.current.has("service") || pending.current.has("runner"))
      throw new Error("Wait for the current provider or settings operation to finish.");
    pending.current.add("settings");
    setBusy(value => ({ ...value, settings: true }));
    try {
      await persist({ ...structuredClone(settingsRef.current), ...patch }, true);
      ++healthEpoch.current;
      automaticHealthSignatures.current = {};
      setAccessHealth({});
      await refreshServices();
      void refresh();
    } finally {
      pending.current.delete("settings");
      setBusy(value => ({ ...value, settings: false }));
    }
  };
  const profileForActive = profiles.find((p) => p.apiAlias === activeModel?.id);
  const context =
    declaredModelContext(activeModel?.contextSize) ??
    (profileForActive ? resolveModelContext(profileForActive, settings.contextSize, library.find((model) => model.path === profileForActive.modelPath)) : null);
  const runnerState = !native ? "Browser preview" : runner?.state || "Checking";
  const providerHasModel = runnerReady && !!snapshot?.models.some(model => ["loaded", "running"].includes(model.state));
  const filtered = library.filter((m) =>
    (m.name + " " + m.path).toLowerCase().includes(filter.toLowerCase()),
  );
  return (
    <div className="app" data-platform={platform}>
      <FieldErrors />
      <DesktopSurface native={native} platform={platform} />
      <header className="topbar" data-tauri-drag-region>
        <div className="section-controls" data-tauri-drag-region>
          <Tooltip content="Back"><button className="icon-button" aria-label="Back" disabled={historyIndex === 0} onClick={() => navigate(pageHistory[historyIndex - 1], historyIndex - 1)}><Icon name="arrowLeft" /></button></Tooltip>
          <Tooltip content="Forward"><button className="icon-button" aria-label="Forward" disabled={historyIndex >= pageHistory.length - 1} onClick={() => navigate(pageHistory[historyIndex + 1], historyIndex + 1)}><Icon name="arrowRight" /></button></Tooltip>
          {page === "agent" && (
            <Tooltip content={agentSidebarOpen ? "Hide conversations" : "Show conversations"}>
              <button className="icon-button section-sidebar-toggle"
                aria-label={agentSidebarOpen ? "Hide conversations" : "Show conversations"}
                aria-expanded={agentSidebarOpen} aria-controls="agent-session-sidebar"
                onClick={() => setAgentSidebarOpen(value => !value)}>
                <Icon name="panelLeft" />
              </button>
            </Tooltip>
          )}
        </div>
        <RunnerControls
          runner={runner} service={serviceStatus} models={snapshot?.models} native={native}
          busy={!!busy.runner} operation={runnerOperation}
          blockedReason={busy.service ? "The boot startup setting is changing."
            : busy.settings ? "Wait for the settings operation to finish."
            : !settingsReady ? "Settings are loading." : undefined}
          onToggle={runnerAction}
        />
        <div className="window-controls-slot" data-tauri-drag-region><WindowControls native={native} platform={platform} onError={text => notify(text, true)} /></div>
      </header>
      <aside className="app-rail" aria-label="Application navigation">
        <nav className="rail-nav" aria-label="Main navigation">
          {NAV.map((item) => (
            <Tooltip content={item.label} side="right" key={item.id}>
              <button
                className={`rail-button ${page === item.id ? "active" : ""}`}
                onClick={() => navigate(item.id)}
                aria-label={item.label}
                aria-current={page === item.id ? "page" : undefined}
              >
                <Icon name={item.icon} />
                {item.id === "sessions" && processing.length > 0 && <span className="rail-activity-dot" />}
              </button>
            </Tooltip>
          ))}
        </nav>
        <div className="rail-bottom">
          <UpdaterButton />
          <Tooltip content="Settings" side="right">
            <button className={`rail-button ${page === "settings" ? "active" : ""}`}
              onClick={() => navigate("settings")} aria-label="Settings"
              aria-current={page === "settings" ? "page" : undefined}>
              <Icon name="settings" />
            </button>
          </Tooltip>
        </div>
      </aside>
      <main className="main">
        <div ref={criticalNoticesRef} className="critical-notices" aria-label="Important notices">
          <Presence show={desktopNeedsRestart} gap={10}><div className="notice warning critical-notice" role="alert"><Icon name="alert" /><div>The desktop process is out of date. Rebuild and restart Llama Deck.</div></div></Presence>
          <Presence show={!!error} gap={10}><div className="notice warning critical-notice" role="alert"><Icon name="alert" /><div>{error}</div><button className="icon-button" aria-label="Dismiss connection error" onClick={() => setError(null)}><Icon name="close" /></button></div></Presence>
          <Presence show={!!importantRunnerError} gap={10}><div className="notice warning critical-notice" role="alert">
            <Icon name={runner?.safetyStopped ? "shield" : "alert"} />
            <div className="memory-safety-content">
              <span>{importantRunnerError}</span>
              {runner?.safetyStopped && <Button small icon="settings" onClick={() => { setMemorySettingsRequested(true); navigate("settings"); }}>Memory settings</Button>}
            </div>
            <button className="icon-button" aria-label="Dismiss provider error" disabled={!!busy.dismissRunnerError} aria-busy={!!busy.dismissRunnerError}
              onClick={() => void action("dismissRunnerError", async () => {
                if (!importantRunnerError) return;
                await api.dismissRunnerError(importantRunnerError);
                setSnapshot(current => current && current.runner.error === importantRunnerError
                  ? {...current, runner: {...current.runner, error: null, state: current.runner.state === "error" ? "stopped" : current.runner.state}}
                  : current);
              })}><Icon name="close" /></button>
          </div></Presence>
        </div>
        <div key={page} ref={contentRef} data-page-motion={pageMotion} className={`content ${page === "agent" ? "content-agent" : ""}`}>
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
                description="Provider status, model activity and system utilization."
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
                          <h3>{activeModel?.name || "No model loaded"}</h3>
                          <p>
                            {activeModel?.id ||
                              "Models load when a client requests an exposed API alias."}
                          </p>
                        </div>
                        {activeModel && <Badge tone="success">Loaded</Badge>}
                      </div>
                      <dl className="info-grid">
                        <div>
                          <dt>Runtime</dt>
                          <dd>{runner?.version || "llama.cpp"}</dd>
                        </div>
                        <div>
                          <dt>
                            {activeModel
                              ? "Allocated context"
                              : "Default context"}
                          </dt>
                          <dd>
                            {activeModel
                              ? context === null ? "Not reported" : contextLabel(context)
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
                          onClick={() => navigate("library")}
                        >
                          API profiles
                        </Button>
                      </div>
                    </div>
                  </Panel>
                  <Panel title="Recent activity" icon="activity">
                    {snapshot?.logs.length ? (
                      <ul className="activity-list">
                        {snapshot.logs
                          .slice(-5)
                          .reverse()
                          .map((log, i) => (
                            <li
                              className="activity-row"
                              key={`${log.timestamp}-${i}`}
                            >
                              <div className="activity-symbol">
                                <Icon
                                  name={
                                    log.level === "error" ? "alert" : "terminal"
                                  }
                                />
                              </div>
                              <div className="activity-copy">
                                <strong>{log.message}</strong>
                                <p>{log.level}</p>
                              </div>
                              <span className="activity-time">
                                {relativeTime(log.timestamp)}
                              </span>
                            </li>
                          ))}
                      </ul>
                    ) : (
                      <Empty icon="activity" title="No runtime events">
                        Provider events appear here.
                      </Empty>
                    )}
                  </Panel>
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
                          value={memory.used != null && memory.total ? 100 * memory.used / memory.total : null}
                          right={memory.used != null && memory.total ? `${bytes(memory.used)} / ${bytes(memory.total)}` : "—"}
                        />}
                        <Meter
                          label={memory.unified ? "Unified memory" : "RAM"}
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
                          enabled profiles · {library.length} GGUF files
                        </span>
                      </div>
                      <p className="status-description">
                        Clients select an exposed alias. Each profile can have a
                        separate context allocation and a matching draft model.
                      </p>
                      <div className="inline-actions" style={{ marginTop: 18 }}>
                        <Button small onClick={() => navigate("library")}>
                          Manage profiles
                        </Button>
                        <Button small onClick={() => navigate("connections")}>
                          Client configuration
                        </Button>
                      </div>
                    </div>
                  </Panel>
                </div>
              </div>
              <footer className="footer-note">
                <span>
                  {snapshot
                    ? `Updated ${new Date(
                        snapshot.timestamp,
                      ).toLocaleTimeString()}`
                    : "No native telemetry in browser preview"}
                </span>
                <span>{enabledProfiles.length} API profiles exposed</span>
              </footer>
            </>
          )}
          {page === "library" && (
            <>
              <PageHeading
                title="Model library"
                description="Scanned GGUF files and the API profiles exposed to clients."
              >
                <Button
                  icon="refresh"
                  busy={!!busy.scan}
                  disabled={!native}
                  disabledReason={nativeReason}
                  onClick={() =>
                    void action("scan", async () =>
                      setLibrary(await api.scanModels()),
                    )
                  }
                >
                  Scan folders
                </Button>
              </PageHeading>
              <LockedSection {...lockProps}>
                <Panel
                  title="Model folders"
                  icon="folder"
                  action={
                    <Button
                      small
                      icon="plus"
                      disabled={!native || !!configReason}
                      disabledReason={!native ? nativeReason : configReason}
                      busy={!!busy.settings}
                      onClick={addFolders}
                    >
                      Add folder
                    </Button>
                  }
                >
                  <div className="panel-body">
                    <div className="folders" style={{ marginBottom: 0 }}>
                      {settings.modelDirectories.length ? (
                        settings.modelDirectories.map((path) => (
                          <div className="folder-chip" key={path}>
                            <Icon name="folder" />
                            <Tooltip
                              content={path}
                              focusable
                              className="folder-path-hint"
                            >
                              <span>{path}</span>
                            </Tooltip>
                            <ControlHint
                              reason={
                                configReason ||
                                "Remove this folder from scanning"
                              }
                            >
                              <button
                                disabled={!native || !!configReason}
                                onClick={() => removeFolder(path)}
                                aria-label={`Remove ${path} from scanning`}
                              >
                                <Icon name="close" />
                              </button>
                            </ControlHint>
                          </div>
                        ))
                      ) : (
                        <span className="form-help">
                          Add a model folder, including an LM Studio download
                          folder if needed. Files are read in place.
                        </span>
                      )}
                    </div>
                  </div>
                </Panel>
              </LockedSection>
              <div className="toolbar" style={{ marginTop: 23 }}>
                <div className="search-field">
                  <Icon name="search" />
                  <input
                    aria-label="Filter local models"
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                    placeholder="Filter models or paths…"
                  />
                </div>
                <span className="tiny muted">
                  {enabledProfiles.length} enabled profiles ·{" "}
                  {bytes(library.reduce((sum, m) => sum + m.sizeBytes, 0))} on
                  disk
                </span>
              </div>
              <LockedSection {...lockProps}>
                <Panel
                  title="Models"
                  icon="harddrive"
                  subtitle="GGUF files on disk. Create an API profile to make a model available to clients."
                >
                  {library.length ? (
                    <div className="table-wrap">
                      <table className="model-table">
                        <thead>
                          <tr>
                            <th>Model file</th>
                            <th>Quantization</th>
                            <th>Size</th>
                            <th>Profiles</th>
                            <th className="model-actions-heading">Actions</th>
                          </tr>
                        </thead>
                        <tbody>
                          {filtered.map((model) => {
                            const matching = profiles.filter(
                              (profile) => profile.modelPath === model.path,
                            );
                            return (
                              <tr key={model.id}>
                                <td>
                                  <div className="table-name">
                                    <div className="model-tile-icon">
                                      <Icon
                                        name={
                                          model.isAuxiliary ? "plug" : "layers"
                                        }
                                      />
                                    </div>
                                    <div>
                                      <div className="model-title">
                                        {model.name}
                                      </div>
                                      <Tooltip
                                        content={model.path}
                                        focusable
                                        className="model-path-hint"
                                      >
                                        <span className="model-path">
                                          {model.path}
                                        </span>
                                      </Tooltip>
                                      {model.error && (
                                        <p className="model-error">
                                          {model.error}
                                        </p>
                                      )}
                                    </div>
                                  </div>
                                </td>
                                <td>
                                  <Badge tone="neutral">
                                    {model.quantization || "GGUF"}
                                  </Badge>
                                </td>
                                <td>{bytes(model.sizeBytes)}</td>
                                <td>
                                  {model.isAuxiliary ? (
                                    <Badge tone="neutral">
                                      Draft / auxiliary
                                    </Badge>
                                  ) : (
                                    <span className="muted">
                                      {matching.length || "None"}
                                    </span>
                                  )}
                                </td>
                                <td>
                                  <div className="model-row-actions raw-model-actions">
                                    {!model.isAuxiliary && (
                                      <Button
                                        small
                                        icon="plus"
                                        ariaLabel={`Create API profile for ${model.name}`}
                                        title="Create API profile"
                                        disabled={
                                          !native ||
                                          !!configReason ||
                                          !!model.error
                                        }
                                        disabledReason={
                                          !native
                                            ? nativeReason
                                            : model.error || configReason
                                        }
                                        onClick={() => createProfile(model)}
                                      />
                                    )}
                                    <button
                                      className="icon-button model-details-button"
                                      onClick={() => setDetail(model)}
                                      aria-label={`Details for ${model.name}`}
                                    >
                                      <Icon name="chevron" />
                                    </button>
                                  </div>
                                </td>
                              </tr>
                            );
                          })}
                          {!filtered.length && (
                            <tr>
                              <td colSpan={5}>
                                <Empty
                                  icon="search"
                                  title="No matching files"
                                />
                              </td>
                            </tr>
                          )}
                        </tbody>
                      </table>
                    </div>
                  ) : (
                    <Empty
                      icon="folder"
                      title="No GGUF files found"
                      action={
                        <Button
                          icon="plus"
                          disabled={!native || !!configReason}
                          disabledReason={!native ? nativeReason : configReason}
                          onClick={addFolders}
                        >
                          Add a folder
                        </Button>
                      }
                    >
                      Choose a folder containing model files, then scan it.
                    </Empty>
                  )}
                </Panel>
              </LockedSection>
              <div className="library-profiles-section">
                <LockedSection {...lockProps}>
                  <Panel
                    title="API profiles"
                    icon="layers"
                    subtitle="Only enabled profiles are exposed to your harness. Each alias has its own context and generation settings."
                    action={
                      <Button
                        small
                        icon="plus"
                        disabled={
                          !native || !!configReason || !availableModels.length
                        }
                        disabledReason={
                          !native
                            ? nativeReason
                            : configReason ||
                              "Scan a complete target model first."
                        }
                        onClick={openProfilePicker}
                      >
                        Create profile
                      </Button>
                    }
                  >
                    {profiles.length ? (
                      <div className="table-wrap">
                        <table className="model-table">
                          <thead>
                            <tr>
                              <th>API alias</th>
                              <th>Context</th>
                              <th>Draft</th>
                              <th>Exposed</th>
                              <th />
                            </tr>
                          </thead>
                          <tbody>
                            {profiles.map((profile) => (
                              <tr key={profile.id}>
                                <td>
                                  <strong className="model-title">
                                    {profile.apiAlias}
                                  </strong>
                                  <div className="model-path">
                                    {profile.name}
                                  </div>
                                </td>
                                <td>
                                  {contextLabel(resolveModelContext(profile, settings.contextSize, library.find((model) => model.path === profile.modelPath)))}
                                </td>
                                <td>
                                  {profile.draft
                                    ? `${
                                        profile.draft.specType ===
                                        "draft-dflash"
                                          ? "DFlash"
                                          : "Draft"
                                      } · ${profile.draft.draftMax}`
                                    : "None"}
                                </td>
                                <td>
                                  <Switch
                                    checked={profile.enabled}
                                    label={`Expose ${profile.apiAlias}`}
                                    disabled={!native || !!configReason}
                                    disabledReason={
                                      !native ? nativeReason : configReason
                                    }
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
                                      disabled={!native || !!configReason}
                                      disabledReason={
                                        !native ? nativeReason : configReason
                                      }
                                      onClick={() => setEditingProfile(profile)}
                                    >
                                      Edit
                                    </Button>
                                    <Button
                                      small
                                      icon="plus"
                                      disabled={!native || !!configReason}
                                      disabledReason={
                                        !native ? nativeReason : configReason
                                      }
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
                          </tbody>
                        </table>
                      </div>
                    ) : (
                      <Empty icon="layers" title="No API profiles">
                        Create a profile from a target model. Clients request
                        its alias; the provider loads its model and optional draft
                        automatically.
                      </Empty>
                    )}
                  </Panel>
                </LockedSection>
              </div>
            </>
          )}
          {page === "discover" && (
            <Discover
              native={native}
              settings={settings}
              system={snapshot?.system || null}
              downloads={snapshot?.downloads || []}
              downloadsReady={
                snapshot ? snapshot.downloadQueueReady ?? true : !native
              }
              downloadError={snapshot?.downloadQueueError || null}
              onNotify={notify}
              onRefresh={refresh}
            />
          )}
          {page === "agent" && (
            <Suspense fallback={<div className="agent-loading" role="status">Opening chat…</div>}>
            <Harness sidebarOpen={agentSidebarOpen} native={native} settings={settings} library={library} running={running} runner={snapshot?.runner} runnerService={serviceStatus} runnerOperation={runnerOperation}
              onStartRunner={() => void action("runner", async () => { await api.startRunner(); void refreshServices(); }, "Provider started.")}
              runnerBusy={!!busy.runner || transitioning} onNotify={notify} onDiscover={() => navigate("discover")} onChatRemotely={native ? () => setChatRemoteOpen(true) : undefined} />
            </Suspense>
          )}
          {page === "sessions" && (
            <Sessions
              snapshot={snapshot}
              settings={settings}
              native={native}
              notify={notify}
              onRefresh={refresh}
            />
          )}
          {page === "connections" && (
            <Connections
              library={library}
              settings={settings}
              remoteStatus={remoteStatus}
              lanStatus={lanStatus}
              hostname={snapshot?.system.hostname}
              serverAddresses={serverAddresses}
              serverUsername={serverUsername}
              preferredAddress={preferredAddress}
              native={native}
              runnerRunning={running || transitioning}
              busySaving={!!busy.settings || !!busy.service || !!busy.runner || transitioning || !settingsReady}
              onError={text => notify(text, true)}
              onSaveRemote={remoteAccess => saveConnections({ remoteAccess })}
              onSaveLocalPort={apiPort => saveConnections({ apiPort })}
              onSaveConnection={saveConnections}
              onCopy={(text) => void copy(text)}
              onExportCa={() => void action("export-ca", async () => { await api.exportRemoteCa(); })}
              onOpenLibrary={() => navigate("library")}
            />
          )}
          {page === "settings" && (
            <>
              <PageHeading
                title="Settings"
                description="Desktop startup, inference defaults and downloads."
              />
              {settingsDirty && (
                <div className="settings-save-bar" role="status">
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
                      disabled={!native || !settingsReady || !!busy.service}
                      disabledReason={
                        !native
                          ? nativeReason
                          : busy.service
                            ? "Wait for the boot startup update to finish."
                            : "Settings are loading."
                      }
                      validate
                      onClick={() => void saveSettings()}
                    >
                      Save changes
                    </Button>
                  </div>
                </div>
              )}
              {settingsSaveError && !pendingNavigation && (
                <div className="settings-save-error">
                  <Notice tone="warning">{settingsSaveError}</Notice>
                </div>
              )}
              <div className="settings-layout">
                <Panel title="Desktop startup" icon="sun">
                  <Setting
                    title="Provider before login"
                    description="Install a system service to start the provider before desktop login. Turning this off removes the service and returns to the app-managed provider. Applies immediately and requires system approval. Encrypted disks still need their boot passphrase."
                  >
                    <Switch
                      label="Provider before login"
                      checked={settings.runnerBeforeLogin}
                      disabled={!!bootStartupReason}
                      disabledReason={bootStartupReason}
                      onChange={() => {
                        const enabled = !settingsRef.current.runnerBeforeLogin;
                        void action(
                          "service",
                          async () => {
                            let failed = false;
                            let failure: unknown;
                            let result: SystemServiceStatus | undefined;
                            try {
                              result = await api.installSystemService(enabled);
                              if (result) setServiceStatus(result);
                            } catch (error) {
                              failed = true;
                              failure = error;
                            }
                            try {
                              const updated = await api.getSettings();
                              adoptSettings(
                                updated,
                                false,
                                undefined,
                                updated.runnerBeforeLogin,
                              );
                            } catch (error) {
                              if (!failed) throw error;
                            } finally {
                              await refreshServices();
                            }
                            if (failed) throw failure;
                            if (result?.warning) notify(result.warning, true);
                            else notify(enabled ? "Boot startup enabled." : "Boot startup disabled.");
                          },
                        );
                      }}
                    />
                  </Setting>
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
                  {(serviceStatusError || serviceStatus?.warning) && (
                    <div className="startup-status-note">
                      <Notice tone="warning">
                        {serviceStatusError || serviceStatus?.warning}
                        <Button
                          small
                          icon="refresh"
                          busy={serviceStatusChecking}
                          onClick={() => void refreshServices()}
                        >
                          Check service status
                        </Button>
                      </Notice>
                    </div>
                  )}
                </Panel>
                <Panel title="Remote chat" icon="globe">
                  <Setting title="Share chat on the local network" description="Use your chats from a paired browser on another device. Models and tools run on this computer.">
                    <div className="remote-chat-setting-controls"><Button small disabled={!native || chatRemoteBusy} onClick={() => {setChatRemoteSection("lan");setChatRemoteOpen(true);}}>Connection details</Button><Switch label="Share chat on the local network" checked={settings.remoteChat.enabled} disabled={!native || chatRemoteBusy} disabledReason={!native ? nativeReason : "Updating chat sharing."} onChange={() => void setChatSharing(!settings.remoteChat.enabled).catch((e) => notify(message(e), true))}/></div>
                  </Setting>
                  <Setting title="Share chat through Tailscale" description="Use your chats from a paired browser outside your local network.">
                    <div className="remote-chat-setting-controls"><Button small disabled={!native||chatRemoteBusy} onClick={()=>{setChatRemoteSection("tailscale");setChatRemoteOpen(true);}}>Connection details</Button><Switch label="Share chat through Tailscale" checked={!!settings.remoteChat.tailscaleEnabled} disabled={!native||chatRemoteBusy} disabledReason={!native?nativeReason:"Updating chat sharing."} onChange={()=>void setChatSharing(!settings.remoteChat.tailscaleEnabled,"tailscale").then(()=>{if(!settings.remoteChat.tailscaleEnabled){setChatRemoteSection("tailscale");setChatRemoteOpen(true);}}).catch(e=>notify(message(e),true))}/></div>
                  </Setting>
                </Panel>
                <LockedSection {...lockProps}>
                  <Panel title="Inference defaults" icon="cpu">
                    <div className="panel-body">
                      <div className="two-col-fields">
                        <Field
                          label="Default context"
                          help="Profiles set to App default inherit this value, capped at each model’s limit. Model limit uses its full declared context. Larger contexts require more memory."
                        >
                          <Select
                            id="default-context"
                            custom={{suffix: "tokens", min: 512, max: 2097152}}
                            value={settingsDraft.contextSize}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                contextSize: Number(e.target.value),
                              }))
                            }
                          >
                            <option value={0}>Model limit</option>
                            {CONTEXT_PRESETS.map((n) => (
                              <option key={n} value={n}>
                                {n.toLocaleString()} tokens
                              </option>
                            ))}
                          </Select>
                        </Field>
                        <Field
                          label="Unload idle models"
                          help="Release model weights and KV cache only after all inference work finishes, including reasoning. The next request reloads the model; the provider stays available."
                        >
                          <Select
                            id="model-idle-timeout"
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
                        </Field>
                        <Field
                          label="GPU layers"
                          help="Use all, auto or a non-negative layer count."
                        >
                          <input
                            id="gpu-layers"
                            className="text-input"
                            value={settingsDraft.gpuLayers}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                gpuLayers: e.target.value,
                              }))
                            }
                          />
                        </Field>
                        <Field
                          label="Default device"
                          help="Empty uses the runtime’s automatic selection."
                        >
                          <input
                            id="default-device"
                            className="text-input"
                            value={settingsDraft.device}
                            onChange={(e) =>
                              setSettingsDraft((s) => ({
                                ...s,
                                device: e.target.value,
                              }))
                            }
                            placeholder="Automatic"
                          />
                        </Field>
                      </div>
                    </div>
                    <Setting
                      title="AMD Vulkan memory workaround"
                      description="Disable host-visible VRAM allocation for Radeon systems affected by a small PCIe BAR aperture."
                    >
                      <Switch
                        label="AMD Vulkan memory workaround"
                        checked={settingsDraft.amdVulkanWorkaround}
                        onChange={() =>
                          setSettingsDraft((s) => ({
                            ...s,
                            amdVulkanWorkaround: !s.amdVulkanWorkaround,
                          }))
                        }
                        disabled={!native || !!busy.settings}
                        disabledReason={
                          !native ? nativeReason : "Settings are being saved."
                        }
                      />
                    </Setting>
                  </Panel>
                  <MemoryProtectionSettings settings={settingsDraft} system={snapshot?.system} onChange={setSettingsDraft} />
                </LockedSection>
                <Panel title="Model downloads" icon="download">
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
                </Panel>
                <UpdateSettings />
                {native && serviceStatus?.installed && (
                  <Panel title="Danger zone" icon="alert" className="danger-zone">
                    <Setting
                      title="Uninstall provider service"
                      description={serviceStatus.warning || "Remove the system service, its startup entries and its permissions. The app-managed provider remains available. Models, settings and downloads are kept."}
                    >
                      <Button
                        icon="trash"
                        variant="danger"
                        disabled={!!serviceRemovalBlocked}
                        disabledReason={serviceRemovalBlocked}
                        onClick={() => {
                          setServiceRemovalError(null);
                          setConfirmServiceRemoval(true);
                        }}
                      >
                        Uninstall service
                      </Button>
                    </Setting>
                  </Panel>
                )}
              </div>
            </>
          )}
        </div>
      </main>
      <div className="toast-stack" aria-live="polite">
        <PresenceList items={toasts} gap={9}>{(t) => (
          <div key={t.id} className={`toast ${t.error ? "error" : ""}`}>
            <Icon name={t.error ? "alert" : "check"} />
            <span>{t.text}</span>
            <button
              aria-label="Dismiss notification"
              onClick={() => setToasts((v) => v.filter((x) => x.id !== t.id))}
            >
              <Icon name="close" style={{ width: 12, height: 12 }} />
            </button>
          </div>
        )}</PresenceList>
      </div>
      {confirmServiceRemoval && (
        <div className={`service-removal-modal ${serviceRemoving ? "is-busy" : ""}`}>
          <Modal
            title="Uninstall provider service?"
            description="Remove startup before login and return to the app-managed provider."
            onClose={() => {
              if (!serviceRemoving) setConfirmServiceRemoval(false);
            }}
            footer={
              <>
                <Button
                  disabled={serviceRemoving}
                  onClick={() => setConfirmServiceRemoval(false)}
                >
                  Cancel
                </Button>
                <Button
                  variant="danger"
                  icon="trash"
                  busy={serviceRemoving}
                  disabled={!!serviceRemovalBlocked}
                  disabledReason={serviceRemovalBlocked}
                  onClick={() => void uninstallService()}
                >
                  {serviceRemoving ? "Uninstalling…" : "Uninstall service"}
                </Button>
              </>
            }
          >
            <div className="service-removal-copy" aria-busy={serviceRemoving}>
              <p>
                This removes the provider service and disables its startup before
                login. Your models, saved settings and downloads are kept.
              </p>
              <p>
                You can still start and stop the provider from the app afterward.
                Your system may ask you to approve removal.
              </p>
              {serviceRemovalError && (
                <Notice tone="warning">{serviceRemovalError}</Notice>
              )}
            </div>
          </Modal>
        </div>
      )}
      {powerModal && <Modal className="permission-dialog power-access-dialog" title="Power readings" description="The standard GPU power reading is unavailable. A fallback sampler requires administrator permission." onClose={() => { if (!powerBusy) setPowerModal(false); }} footer={<Button variant="primary" busy={powerBusy} onClick={async () => {
        setPowerBusy(true); setPowerError(null);
        try { const enabled = !(powerEnabled ?? (gpu?.powerAccess === "enabled")); await api.setPowerAccess(enabled); setPowerEnabled(enabled); setPowerModal(false); }
        catch (e) { setPowerError(message(e)); }
        finally { setPowerBusy(false); }
      }}>{(powerEnabled ?? (gpu?.powerAccess === "enabled")) ? "Remove access" : "Unlock power readings"}</Button>}>
        <p>The fallback sampler reads GPU power every 10 seconds and remains available after restarting your Mac. Permission is requested once. Your password is handled by macOS and is never saved by Llama Deck.</p>
        <p>You can remove the sampler here. Power readings are estimates and depend on hardware support.</p>
        {powerError && <Notice tone="danger">{powerError}</Notice>}
      </Modal>}
      {pendingNavigation && (
        <Modal
          title="Save your settings?"
          description="You have unsaved changes. Save or discard them before leaving Settings."
          onClose={() => {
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
                disabled={!!busy.service}
                disabledReason="Wait for the boot startup update to finish."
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
          busy={!!busy.settings}
          onSave={saveProfile}
          onDelete={
            profiles.some((p) => p.id === editingProfile.id)
              ? () => deleteProfile(editingProfile.id)
              : undefined
          }
          onClose={() => setEditingProfile(null)}
        />
      )}{" "}
      {chatRemoteOpen && <RemoteChatDialog initialSection={chatRemoteSection} onSectionChange={setChatRemoteSection} onClose={() => setChatRemoteOpen(false)} onEnabledChange={setChatSharing} onNotify={notify}/>}
      {detail && (
        <Modal
          title={detail.name}
          description="GGUF metadata"
          onClose={() => {
            if (!busy["delete-model"]) {
              setDetail(null);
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
                  {runtimeLocked && (
                    <Button
                      busy={!!busy.runner}
                      onClick={() =>
                        void action("runner", () => api.stopRunner())
                      }
                    >
                      Stop provider to delete
                    </Button>
                  )}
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
              API profiles that use it as their main or draft model will also be
              removed. This cannot be undone.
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
                      p.draft?.modelPath === detail.path,
                  )
                  .map(
                    (p) =>
                      p.apiAlias +
                      (p.draft?.modelPath === detail.path ? " (draft)" : ""),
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
}: {
  label: string;
  value: number | null | undefined;
  right: string;
}) {
  return (
    <div>
      <div className="meter-line">
        <span>{label}</span>
        <strong>{right}</strong>
      </div>
      <div className="meter">
        <i
          style={{
            width: `${Math.min(100, Math.max(0, value || 0))}%`,
            opacity: value == null ? 0 : 1,
          }}
        />
      </div>
    </div>
  );
}
