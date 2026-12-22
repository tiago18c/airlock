// Keeps the keyboard in the topmost dialog (`Modal`, ui/modal.rs) while one is
// open, and gives it back when it closes. Run once, by the shell, before any
// dialog opens. It works from the page as it stands, so a dialog drawn under
// another waits its turn whichever opened first.
if (!window.__airlockModals) {
  window.__airlockModals = true;

  const FOCUSABLE = "a[href], button, input, select, textarea, summary, [tabindex]";
  // The topmost backdrop, as Android's Back finds it (MainActivity.kt), and its
  // dialog when a `Modal` drew it.
  const z = (e) => parseInt(getComputedStyle(e).zIndex, 10) || 0;
  const topmost = () =>
    [...document.querySelectorAll(".modal-backdrop")].reduce((a, b) => (a && z(a) > z(b) ? a : b), null);
  const dialogOf = (backdrop) => backdrop?.querySelector(":scope > [data-modal]");
  const stops = (dialog) =>
    [...dialog.querySelectorAll(FOCUSABLE)].filter(
      (e) => e.tabIndex >= 0 && !e.matches(":disabled") && e.getClientRects().length,
    );
  // An element with all that holds it, kept for when some of it has gone.
  const trail = (e) => {
    const all = [];
    for (; e; e = e.parentElement) all.push(e);
    return all;
  };

  // What was last focused or pressed. WebKit focuses no button on a press.
  let last = trail(document.activeElement);
  // The dialogs open, each with what had the keyboard before it.
  let open = [];
  let backwards = false;

  // Where the keyboard goes back to: the element, or when it closed with its
  // menu or card, the button or address that opens it.
  const home = () => {
    const e = last.find((e) => e.isConnected && e.matches(`${FOCUSABLE}, .pane-menu`));
    return e?.matches(".pane-menu") ? e.querySelector("button") : e;
  };

  new MutationObserver(() => {
    const gone = open.filter(({ dialog }) => !dialog.isConnected);
    open = open.filter(({ dialog }) => dialog.isConnected);
    const nowhere = document.activeElement === document.body;
    if (gone.length && nowhere) last = gone[0].before;
    const opened = [...document.querySelectorAll("[data-modal]")].filter(
      (dialog) => !open.some((one) => one.dialog === dialog),
    );
    for (const dialog of opened) open.push({ dialog, before: last });
    if (!gone.length && !opened.length) return;

    const top = topmost();
    if (!top) {
      if (nowhere) home()?.focus({ preventScroll: true });
      return;
    }
    const dialog = dialogOf(top);
    if (!dialog || dialog.contains(document.activeElement)) return;
    const back = gone.length ? home() : null;
    if (back && dialog.contains(back)) back.focus({ preventScroll: true });
    if (!dialog.contains(document.activeElement)) {
      (dialog.querySelector("[autofocus]") ?? dialog).focus({ preventScroll: true });
    }
  }).observe(document.documentElement, { childList: true, subtree: true });

  document.addEventListener(
    "pointerdown",
    (e) => {
      last = trail(e.target.closest(FOCUSABLE) ?? e.target);
    },
    true,
  );
  document.addEventListener("focusin", (e) => {
    last = trail(e.target);
    // Tab from the middle of a dialog into the page under it.
    const dialog = dialogOf(topmost());
    if (dialog && !dialog.contains(e.target)) {
      (stops(dialog).at(backwards ? -1 : 0) ?? dialog).focus();
    }
  });
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Tab" && e.key !== "Escape") return;
      const top = topmost();
      const dialog = dialogOf(top);
      if (e.key === "Escape") {
        // Pressed while the keyboard is under the top dialog, or nowhere, as
        // when the button that had it was disabled.
        if (!top || top.contains(e.target)) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        dialog?.dispatchEvent(new KeyboardEvent("keydown", e));
        return;
      }
      backwards = e.shiftKey;
      if (!dialog) return;
      const all = stops(dialog);
      const at = document.activeElement;
      const leaves = e.shiftKey ? at === dialog || at === all[0] : at === all.at(-1);
      if (leaves || !all.length) {
        e.preventDefault();
        (all.at(e.shiftKey ? -1 : 0) ?? dialog).focus();
      }
    },
    true,
  );
}
