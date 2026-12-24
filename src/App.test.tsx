// @vitest-environment jsdom
// The UI with a fake backend: day navigation, stale answers, keyboard labeling, totals.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import { api, type Dashboard, type DayReply, type Session, type Summary } from "./lib/api";
import { HOUR_MS, coverage, prevDay, startOfDay } from "./lib/format";

vi.mock("./lib/api", () => {
  const names = ["status", "day", "summary", "projects", "dashboard", "createLabel", "resumeTracking", "openDataFolder"];
  return { api: Object.fromEntries(names.map((n) => [n, vi.fn()])) };
});
const mock = vi.mocked(api);

const today = startOfDay(new Date());
const yesterday = prevDay(today);

const summary = (from: number, to: number, headline: string): Summary => ({
  start_ms: from,
  end_ms: to,
  first_ms: from,
  last_ms: to,
  active_ms: to - from,
  headline,
  switches: 0,
  apps: [{ name: headline, kind: null, ms: to - from, children: [] }],
});

const totals = (day: Date, t: Partial<Dashboard>): Dashboard => ({
  from_ms: day.getTime(),
  to_ms: day.getTime() + 24 * HOUR_MS,
  active_ms: 0,
  labeled_ms: 0,
  unlabeled_ms: 0,
  manual_ms: 0,
  projects: [],
  days: [],
  summary: summary(day.getTime(), day.getTime() + HOUR_MS, ""),
  ...t,
});

/** A day with one unlabeled session at 09–10 and one at 05–06 (outside working hours). */
function dayWith(day: Date, headline: string): DayReply {
  const session = (hour: number, text: string): Session => {
    const [from, to] = [new Date(day).setHours(hour), new Date(day).setHours(hour + 1)];
    return { start_ms: from, end_ms: to, summary: summary(from, to, text) };
  };
  return {
    totals: totals(day, { active_ms: 2 * HOUR_MS, unlabeled_ms: 2 * HOUR_MS }),
    sessions: [session(5, `${headline} early`), session(9, headline)],
    labels: [],
    projects: [{ id: "p", name: "Work", color: "#257de0", archived: false, labels: 0 }],
    session_gap_ms: 5 * 60_000,
  };
}

const block = (name: RegExp) => screen.findByRole("button", { name });

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  mock.status.mockResolvedValue({
    tracker: {
      state: "active", app: "Finder", context: null, title: null, since_ms: null, idle_s: 0,
      interval_s: 2, on_battery: false, paused_until_ms: null, error: null,
    },
    data_dir: "/data",
    screen_recording: true,
    dev_build: false,
  });
  mock.projects.mockResolvedValue([]);
});
afterEach(() => {
  cleanup();
  vi.resetAllMocks();
  vi.unstubAllGlobals();
});

test("a day that can't be loaded shows an error, never the day before it", async () => {
  mock.day.mockResolvedValueOnce(dayWith(today, "Today app"));
  render(<App />);
  fireEvent.keyDown(await block(/^Today app,/), { key: "Enter" });
  expect(screen.getByText("Selected session")).toBeTruthy();
  expect(screen.getByText(/outside 08–19/)).toBeTruthy();

  mock.day.mockRejectedValueOnce("disk I/O error");
  fireEvent.click(screen.getByLabelText("Previous day"));
  expect(screen.queryByText(/Today app/)).toBeNull(); // gone at once, not after the answer
  await screen.findByText("Could not load this day.");
  expect(screen.queryByText(/Today app/)).toBeNull(); // blocks and breakdown
  expect(screen.queryByText(/outside 08–19/)).toBeNull();
  expect(screen.queryByRole("complementary")).toBeNull(); // panel and label editor

  mock.day.mockResolvedValueOnce(dayWith(yesterday, "Yesterday app"));
  fireEvent.click(screen.getByText("Retry"));
  await block(/^Yesterday app,/);
  expect(screen.queryByText("Could not load this day.")).toBeNull();
});

test("late answers never replace the day on screen", async () => {
  // Today → yesterday → today, answered in the order: 3rd, 2nd, 1st.
  const answers: ((d: DayReply) => void)[] = [];
  mock.day.mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
  render(<App />);
  fireEvent.click(screen.getByLabelText("Previous day"));
  fireEvent.click(screen.getByLabelText("Next day"));
  expect(answers.length).toBe(3);
  await act(async () => answers[2](dayWith(today, "Newest")));
  await act(async () => answers[1](dayWith(yesterday, "Yesterday app")));
  await act(async () => answers[0](dayWith(today, "Oldest")));
  await block(/^Newest,/);
  expect(screen.queryByText(/Yesterday app|Oldest/)).toBeNull();
});

test("a failed refresh keeps the same day, marked as old", async () => {
  mock.day.mockResolvedValueOnce(dayWith(today, "Today app"));
  render(<App />);
  await block(/^Today app,/);
  mock.day.mockRejectedValueOnce("busy");
  fireEvent(document, new Event("visibilitychange")); // coming back to the window refreshes
  await screen.findByText(/Could not refresh: this is from/);
  await block(/^Today app,/);
});

test("a session can be labeled with the keyboard only", async () => {
  mock.day.mockResolvedValue(dayWith(today, "Today app"));
  mock.createLabel.mockResolvedValue("id");
  render(<App />);
  const session = await block(/^Today app,/);
  session.focus();
  fireEvent.keyDown(session, { key: "Enter" });
  expect(document.activeElement).toBe(screen.getByRole("complementary"));

  const description = screen.getByLabelText(/Description/);
  fireEvent.keyDown(description, { key: "Escape" }); // typing is never interrupted
  fireEvent.change(description, { target: { value: "Review" } });
  fireEvent.change(screen.getByLabelText("Project"), { target: { value: "p" } });
  fireEvent.submit(description.closest("form")!);
  await waitFor(() => expect(mock.createLabel).toHaveBeenCalledOnce());
  expect(mock.createLabel.mock.calls[0][0]).toMatchObject({ project_id: "p", description: "Review", source: "session" });

  fireEvent.keyDown(screen.getByRole("complementary"), { key: "Escape" });
  expect(screen.getByText("Whole day")).toBeTruthy();
  expect(document.activeElement).toBe(session);
});

test("the start and end of a selection can be typed instead of dragged", async () => {
  mock.day.mockResolvedValue(dayWith(yesterday, "App"));
  mock.summary.mockResolvedValue(summary(0, HOUR_MS, "Part"));
  render(<App />);
  fireEvent.click(screen.getByLabelText("Previous day"));
  fireEvent.keyDown(await block(/^App,/), { key: "Enter" });
  const at = (h: number, m: number) => new Date(yesterday).setHours(h, m);
  fireEvent.change(screen.getByLabelText("From"), { target: { value: "09:15" } });
  fireEvent.change(screen.getByLabelText("To"), { target: { value: "09:45" } });
  fireEvent.keyDown(screen.getByLabelText("To"), { key: "Enter" });
  await screen.findByText("Selected range");
  expect(mock.summary).toHaveBeenLastCalledWith(at(9, 15), at(9, 45));

  // An end before the start is refused: the range stays.
  fireEvent.change(screen.getByLabelText("To"), { target: { value: "08:00" } });
  fireEvent.keyDown(screen.getByLabelText("To"), { key: "Enter" });
  expect(screen.getByLabelText<HTMLInputElement>("To").value).toBe("09:45");
});

test("a write error replaces the healthy status", async () => {
  mock.day.mockResolvedValue(dayWith(today, "App"));
  const healthy = await mock.status();
  mock.status.mockResolvedValue({ ...healthy, tracker: { ...healthy.tracker, error: "Can't write to the database (full)." } });
  render(<App />);
  expect((await screen.findByRole("alert")).textContent).toContain("Can't write to the database (full).");
  expect(screen.queryByText("Tracking")).toBeNull();
});

test("the dashboard keeps coverage and project time apart", async () => {
  mock.day.mockResolvedValue(dayWith(today, "App"));
  // 6 h active, 4 h of them labeled, plus 1 h added by hand outside activity.
  mock.dashboard.mockResolvedValue(
    totals(today, { active_ms: 6 * HOUR_MS, unlabeled_ms: 2 * HOUR_MS, labeled_ms: 5 * HOUR_MS, manual_ms: HOUR_MS }),
  );
  render(<App />);
  fireEvent.click(screen.getByText("Dashboard"));
  await screen.findByText("67% of active time");
  const values = [...document.querySelectorAll(".tile-value")].map((e) => e.textContent);
  expect(values).toEqual(["6h 00m", "4h 00m", "2h 00m"]);
  expect(screen.getByText(/in total/).textContent).toBe("5h 00m in total, of which 1h 00m added by hand");
});

test("no percentage without tracked time", () => {
  expect(coverage({ active_ms: 0, unlabeled_ms: 0 })).toEqual({ labeledMs: 0, percent: null });
  expect(coverage({ active_ms: 4 * HOUR_MS, unlabeled_ms: HOUR_MS }).percent).toBe(75);
});
