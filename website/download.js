(() => {
  const API_URL = "https://api.github.com/repos/Anthodev/furami/releases/latest";
  const RELEASES_URL = "https://github.com/Anthodev/furami/releases";
  const TIMEOUT_MS = 3000;

  function validatedDownloadUrl(release) {
    if (!release || typeof release !== "object" || !Array.isArray(release.assets)) return null;
    const tag = release.tag_name;
    if (typeof tag !== "string" || !tag || /[\s/?#\\]/.test(tag)) return null;

    const name = `Furami-${tag}-Linux-x64.AppImage`;
    const asset = release.assets.find(
      item => item && typeof item === "object" && item.name === name && typeof item.browser_download_url === "string",
    );
    if (!asset) return null;

    let url;
    try {
      url = new URL(asset.browser_download_url);
    } catch {
      return null;
    }
    const expectedPath = `/Anthodev/furami/releases/download/${tag}/${name}`;
    if (
      url.origin !== "https://github.com" ||
      url.pathname !== expectedPath ||
      url.search ||
      url.hash ||
      url.username ||
      url.password
    ) {
      return null;
    }
    return url.href;
  }

  async function resolveDownloadUrl() {
    const controller = new AbortController();
    let timer;
    const timeout = new Promise((_, reject) => {
      timer = setTimeout(() => {
        controller.abort();
        reject(new Error("GitHub API request timed out"));
      }, TIMEOUT_MS);
    });
    const request = (async () => {
      const response = await fetch(API_URL, {
        credentials: "omit",
        headers: { Accept: "application/vnd.github+json" },
        signal: controller.signal,
      });
      if (!response.ok) return null;
      return validatedDownloadUrl(await response.json());
    })();
    try {
      return await Promise.race([request, timeout]);
    } finally {
      clearTimeout(timer);
    }
  }

  let pending = false;
  for (const link of document.querySelectorAll(`a[href="${RELEASES_URL}"]`)) {
    if (link.textContent.trim() !== "Get the AppImage") continue;
    link.addEventListener("click", async event => {
      // Modified clicks (new tab/window) and non-primary buttons keep the native link behaviour.
      if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      event.preventDefault();
      if (pending) return;
      pending = true;
      const fallback = link.href;
      try {
        window.location.href = (await resolveDownloadUrl()) ?? fallback;
      } catch {
        window.location.href = fallback;
      } finally {
        pending = false;
      }
    });
  }
})();
