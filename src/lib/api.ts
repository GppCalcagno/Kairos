// Types and calls for the Rust commands (src-tauri/src/lib.rs).
import { invoke } from "@tauri-apps/api/core";

export type TrackerState = "starting" | "active" | "idle" | "locked" | "no_window";

export type TrackerStatus = {
  state: TrackerState;
  app: string | null;
  context: string | null;
  title: string | null;
  since_ms: number | null;
  idle_s: number;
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

export const api = {
  status: () => invoke<StatusReply>("get_status"),
  events: (fromMs: number, toMs: number) => invoke<EventRow[]>("get_events", { fromMs, toMs }),
  sessions: (fromMs: number, toMs: number) => invoke<Session[]>("get_sessions", { fromMs, toMs }),
  summary: (fromMs: number, toMs: number) => invoke<Summary>("get_summary", { fromMs, toMs }),
  requestScreenRecording: () => invoke<boolean>("request_screen_recording"),
};
