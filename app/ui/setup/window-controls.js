const invoke = (command, args) => window.__TAURI_INTERNALS__.invoke(command, args);
const maximize = document.querySelector('[data-window-action="toggle-maximize"]');

document.querySelectorAll("[data-window-action]").forEach(button => {
  button.addEventListener("click", () => {
    void invoke("window_control", { action: button.dataset.windowAction });
  });
});

const updateMaximizeLabel = async () => {
  try {
    const isMaximized = await invoke("window_control_state");
    maximize.setAttribute("aria-label", isMaximized ? "Restore" : "Maximize");
    maximize.title = isMaximized ? "Restore" : "Maximize";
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
  void updateMaximizeLabel();
});
window.addEventListener("focus", updateMaximizeLabel);
watchWindowScale();
updateMaximizeBounds();
void updateMaximizeLabel();
