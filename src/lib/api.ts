// Types and calls for the Rust commands (src-tauri/src/lib.rs).
import { invoke } from "@tauri-apps/api/core";

export type TrackerState = "starting" | "active" | "idle" | "locked" | "no_window" | "paused";

export type TrackerStatus = {
  state: TrackerState;
  app: string | null;
  context: string | null;
  title: string | null;
  since_ms: number | null;
  idle_s: number;
  /** Seconds until the next look, after the adaptive rules. */
  interval_s: number;
  on_battery: boolean;
  /** Paused from the tray until this moment. */
  paused_until_ms: number | null;
  /** Activity is not being recorded, and why. */
  error: string | null;
};

export type StatusReply = {
  tracker: TrackerStatus;
  data_dir: string;
  screen_recording: boolean;
  dev_build: boolean;
};

export type EventRow = {
  id: string;
  start_ms: number;
  end_ms: number;
  app: string;
  title: string | null;
  url: string | null;
  context_kind: "site" | "workspace" | null;
  context: string | null;
};

export type SummaryItem = {
  name: string;
  kind: "site" | "workspace" | null;
  ms: number;
  children: SummaryItem[];
};

export type Summary = {
  start_ms: number;
  end_ms: number;
  first_ms: number | null;
  last_ms: number | null;
  active_ms: number;
  headline: string;
  switches: number;
  apps: SummaryItem[];
};

export type Session = { start_ms: number; end_ms: number; summary: Summary };

/** A project is just a name and a color. */
export type Project = { id: string; name: string; color: string; archived: boolean; labels: number };

export type LabelSource = "session" | "range" | "manual";

/** A labeled time range (one label per moment). `open`: still following an ongoing session. */
export type Label = {
  id: string;
  project_id: string | null;
  description: string | null;
  start_ms: number;
  end_ms: number;
  open: boolean;
  source: LabelSource;
};

export type NewLabel = {
  project_id: string;
  description: string | null;
  start_ms: number;
  /** null = follow the ongoing session until it ends */
  end_ms: number | null;
  source: LabelSource;
};

export type ProjectTime = { project_id: string; ms: number };

export type DayStat = {
  start_ms: number;
  end_ms: number;
  active_ms: number;
  unlabeled_ms: number;
  projects: ProjectTime[];
};

export type Dashboard = {
  from_ms: number;
  to_ms: number;
  active_ms: number;
  /** All project time, manual activities included. */
  labeled_ms: number;
  unlabeled_ms: number;
  /** The part of `labeled_ms` added by hand (it can overlap active time). */
  manual_ms: number;
  projects: ProjectTime[];
  days: DayStat[];
  summary: Summary;
};

/** Everything the Timeline shows for one day, read at the same moment. */
export type DayReply = {
  totals: Dashboard;
  sessions: Session[];
  labels: Label[];
  projects: Project[];
  session_gap_ms: number;
};

export type AutostartReply = { available: boolean; enabled: boolean };

export type TrackingOptions = { interval_s: number; idle_limit_min: number; session_gap_min: number };

export type DeviceInfo = { device_id: string; name: string; last_seen_ms: number };

export type SyncStatus = {
  configured: boolean;
  connected: boolean;
  email: string | null;
  syncing: boolean;
  signing_in: boolean;
  last_sync_ms: number | null;
  last_error: string | null;
  this_device: string;
  devices: DeviceInfo[];
  folder: string;
};

export const api = {
  status: () => invoke<StatusReply>("get_status"),
  events: (fromMs: number, toMs: number) => invoke<EventRow[]>("get_events", { fromMs, toMs }),
  day: (fromMs: number, toMs: number) => invoke<DayReply>("get_day", { fromMs, toMs }),
  summary: (fromMs: number, toMs: number) => invoke<Summary>("get_summary", { fromMs, toMs }),
  projects: () => invoke<Project[]>("list_projects"),
  projectColors: () => invoke<string[]>("project_colors"),
  createProject: (name: string) => invoke<Project>("create_project", { name }),
  updateProject: (id: string, name: string, color: string) => invoke<void>("update_project", { id, name, color }),
  setProjectArchived: (id: string, archived: boolean) => invoke<void>("set_project_archived", { id, archived }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),
  createLabel: (label: NewLabel) => invoke<string>("create_label", { label }),
  updateLabel: (id: string, projectId: string, description: string | null) =>
    invoke<void>("update_label", { id, projectId, description }),
  endLabelNow: (id: string) => invoke<void>("end_label_now", { id }),
  deleteLabel: (id: string) => invoke<void>("delete_label", { id }),
  /** `bounds`: local midnights, N days → N+1 values. */
  dashboard: (bounds: number[]) => invoke<Dashboard>("get_dashboard", { bounds }),
  trackingOptions: () => invoke<TrackingOptions>("get_tracking_options"),
  setTrackingInterval: (seconds: number) => invoke<void>("set_tracking_interval", { seconds }),
  setIdleLimit: (minutes: number) => invoke<void>("set_idle_limit", { minutes }),
  setSessionGap: (minutes: number) => invoke<void>("set_session_gap", { minutes }),
  getAutostart: () => invoke<AutostartReply>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),
  syncStatus: () => invoke<SyncStatus>("get_sync_status"),
  syncConnect: () => invoke<void>("sync_connect"),
  syncNow: () => invoke<void>("sync_now"),
  syncDisconnect: () => invoke<void>("sync_disconnect"),
  resumeTracking: () => invoke<void>("resume_tracking"),
  openDataFolder: () => invoke<void>("open_data_folder"),
  requestScreenRecording: () => invoke<boolean>("request_screen_recording"),
};
