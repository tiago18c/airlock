import type { BridgeState } from "./protocol";

const status = document.querySelector<HTMLParagraphElement>("#status");
const pending = document.querySelector<HTMLUListElement>("#pending");
const waiting = document.querySelector<HTMLElement>("#waiting");

/** What a site asked for, in the words of the app's own buttons. */
const ASKED: Record<string, string> = {
  connect: "Connect",
  disconnect: "Disconnect",
  signTransaction: "Sign",
  signAndSendTransaction: "Sign and send",
  signAndSendAllTransactions: "Sign and send",
  signMessage: "Sign message",
  signIn: "Sign in",
};
const port = chrome.runtime.connect({ name: "popup" });

port.onMessage.addListener((state: BridgeState) => {
  render(state);
});

function render(state: BridgeState): void {
  if (!status || !pending || !waiting) return;
  status.className = "";
  if (state.host === "connected" && state.role === "dev-stub") {
    status.className = "warn";
    status.textContent =
      "Development listener only; it does not approve requests. Start Airlock.";
  } else if (state.host === "connected") {
    status.className = "ok";
    status.textContent = "Connected to Airlock.";
  } else if (state.host === "missing") {
    status.className = "bad";
    status.textContent =
      "bridge-host not found. Run bridge-host install, then restart the browser.";
  } else {
    status.className = "warn";
    status.textContent = state.lastError ?? "Airlock is not running.";
  }

  pending.replaceChildren();
  waiting.hidden = state.pending.length === 0;
  for (const request of state.pending) {
    const item = document.createElement("li");
    const code = document.createElement("code");
    code.textContent = request.shortCode;
    const detail = document.createElement("div");
    detail.textContent = `${ASKED[request.method] ?? request.method} · ${request.origin}`;
    item.append(code, detail);
    pending.append(item);
  }
}
