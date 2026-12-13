import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";

/** Shows the error instead of a blank window if the UI crashes. Tracking keeps running in Rust. */
class ErrorBoundary extends React.Component<{ children: React.ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  render() {
    if (!this.state.error) return this.props.children;
    return (
      <div style={{ padding: 24, fontFamily: "ui-monospace, monospace", fontSize: 12, whiteSpace: "pre-wrap" }}>
        <h3 style={{ fontFamily: "inherit" }}>Kairos UI error (tracking is still running)</h3>
        {String(this.state.error)}
        {"\n\n"}
        {this.state.error.stack}
        {"\n\n"}
        <button onClick={() => location.reload()}>Reload</button>
      </div>
    );
  }
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
