const releases = "https://github.com/Anthodev/furami/releases";
const latest = "https://api.github.com/repos/Anthodev/furami/releases/latest";

export function validatedAsset(release) {
  const tag = release?.tag_name;
  if (typeof tag !== "string" || !/^[a-zA-Z0-9][a-zA-Z0-9._+-]*$/.test(tag)) return null;
  if (release.draft || release.prerelease || !Array.isArray(release.assets)) return null;

  // Return our own URL, and only if GitHub advertised that exact asset.
  const name = `Furami-${tag}-Linux-x64.AppImage`;
  const url = `${releases}/download/${tag}/${name}`;
  const asset = release.assets.find(item => item?.name === name && item.browser_download_url === url);
  if (!asset) return null;
  const size = Number.isSafeInteger(asset.size) && asset.size > 0
    ? `${Math.round(asset.size / 1048576)} MiB`
    : null;
  return { url, size };
}

export async function latestAsset() {
  const controller = new AbortController();
  let timer;
  const timeout = new Promise(resolve => {
    timer = setTimeout(() => {
      controller.abort();
      resolve(null);
    }, 3000);
  });
  const request = async () => {
    const response = await fetch(latest, {
      credentials: "omit",
      headers: { Accept: "application/vnd.github+json" },
      signal: controller.signal,
    });
    return response.ok ? validatedAsset(await response.json()) : null;
  };
  try {
    return await Promise.race([request(), timeout]);
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
  }
}

export function installDownloads(page = document, navigation = location) {
  let request;
  const getAsset = () => (request ??= latestAsset());
  const slots = page.querySelectorAll("[data-size]");
  if (slots.length) {
    getAsset().then(asset => {
      if (!asset?.size) return;
      for (const slot of slots) slot.textContent = asset.size;
    });
  }

  let pending = false;
  for (const link of page.querySelectorAll(`a[data-download][href="${releases}"]`)) {
    link.addEventListener("click", async event => {
      if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey ||
          event.shiftKey || event.altKey || (link.target && link.target !== "_self")) return;

      event.preventDefault();
      if (pending) return;
      pending = true;
      try {
        const asset = await getAsset();
        navigation.assign(asset?.url ?? releases);
      } finally {
        pending = false;
      }
    });
  }
}
