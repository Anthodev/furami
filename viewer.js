(() => {
  // Keep the image URL available for new tabs and browsers without modal dialogs.
  const viewer = document.querySelector("#viewer");
  const zoom = viewer.querySelector("[type=button]");
  document.querySelector("#preview a").addEventListener("click", event => {
    if (!viewer.showModal || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    zoom.setAttribute("aria-pressed", "false");
    viewer.showModal();
  });
  zoom.addEventListener("click", () => {
    zoom.setAttribute("aria-pressed", String(zoom.getAttribute("aria-pressed") !== "true"));
  });
})();
