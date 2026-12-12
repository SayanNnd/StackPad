const invoke = (command, args) => window.__TAURI_INTERNALS__.invoke(command, args);
const maximize = document.querySelector('[data-window-action="toggle-maximize"]');

document.querySelectorAll("[data-window-action]").forEach(button => {
  button.addEventListener("click", () => {
    void invoke("window_control", { action: button.dataset.windowAction });
  });
});

const updateMaximizeControl = async () => {
  try {
    const isMaximized = await invoke("window_control_state");
    maximize.setAttribute("aria-label", isMaximized ? "Restore" : "Maximize");
    maximize.title = isMaximized ? "Restore" : "Maximize";
    maximize.toggleAttribute("data-maximized", isMaximized);
  } catch {}
};

const updateMaximizeBounds = () => {
  const rect = maximize.getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  void invoke("window_control_bounds", {
    left: rect.left * scale, top: rect.top * scale,
    right: rect.right * scale, bottom: rect.bottom * scale,
  }).catch(() => {});
};
const watchWindowScale = () => {
  const media = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
  media.addEventListener("change", () => {
    updateMaximizeBounds();
    watchWindowScale();
  }, { once: true });
};

new ResizeObserver(updateMaximizeBounds).observe(maximize);
window.addEventListener("resize", () => {
  updateMaximizeBounds();
  void updateMaximizeControl();
});
window.addEventListener("focus", updateMaximizeControl);
watchWindowScale();
updateMaximizeBounds();
void updateMaximizeControl();
