import assert from "node:assert/strict";
import test from "node:test";
import { installDownloads, latestAsset, validatedAsset } from "../src/download.js";

const tag = "v2.7.2";
const name = `Furami-${tag}-Linux-x64.AppImage`;
const url = `https://github.com/Anthodev/furami/releases/download/${tag}/${name}`;
const asset = { name, browser_download_url: url, size: 47_200_000 };
const release = { tag_name: tag, assets: [{ name: "source.zip" }, asset] };

test("only the exact stable Furami release asset supplies the URL and size", () => {
  assert.deepEqual(validatedAsset(release), { url, size: "45 MiB" });
  for (const invalid of [
    null, {}, { ...release, assets: {} }, { ...release, draft: true },
    { ...release, prerelease: true }, { ...release, tag_name: "v2.7.3" },
    { ...release, assets: [{ ...asset, name: "other.AppImage" }] },
    { ...release, assets: [{ ...asset, browser_download_url: null }] },
  ]) assert.equal(validatedAsset(invalid), null);

  for (const value of [
    url.replace("https:", "http:"), url.replace("github.com", "github.com.example"),
    url.replace("github.com", "user@github.com"), url.replace("Anthodev/", "Someone/"),
    url.replace(tag, "v2.7.3"), url + "?extra", url + "#fragment", url + ".sha256",
  ]) {
    assert.equal(validatedAsset({ ...release, assets: [{ ...asset, browser_download_url: value }] }), null);
  }
});

test("never interpolate URL syntax from a tag, even with a matching name", () => {
  for (const bad of [".", "..", "a/b", "a?b", "a#b", "a%2fb", "a\\b", "a b"]) {
    const data = {
      tag_name: bad,
      assets: [{ ...asset, name: name.replace(tag, bad), browser_download_url: url.replaceAll(tag, bad) }],
    };
    assert.equal(validatedAsset(data), null);
  }
});

test("invalid sizes leave the static label alone", () => {
  for (const size of [0, -1, 0.1, null, "100", Infinity, NaN]) {
    const data = { ...release, assets: [{ ...asset, size }] };
    assert.equal(validatedAsset(data).size, null);
  }
});

test("request errors and non-success responses fall back to Releases", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async () => Response.json(release));
  assert.deepEqual(await latestAsset(), { url, size: "45 MiB" });
  fetch.mock.mockImplementation(async () => Response.json(release, { status: 404 }));
  assert.equal(await latestAsset(), null);
  fetch.mock.mockImplementation(async () => new Response("not JSON"));
  assert.equal(await latestAsset(), null);
  fetch.mock.mockImplementation(async () => { throw new Error("offline"); });
  assert.equal(await latestAsset(), null);
});

test("size and download share one request; modified clicks stay native", async (t) => {
  const fetch = t.mock.method(globalThis, "fetch", async () => Response.json(release));
  const size = { textContent: "—" };
  const link = { addEventListener(_, handler) { this.click = handler; } };
  const page = { querySelectorAll: selector => selector === "[data-size]" ? [size] : [link] };
  const navigation = { assign: t.mock.fn() };
  installDownloads(page, navigation);

  const preventDefault = t.mock.fn();
  for (const modifier of [{ ctrlKey: true }, { shiftKey: true }, { altKey: true },
    { metaKey: true }, { button: 1 }, { defaultPrevented: true }]) {
    await link.click({ button: 0, preventDefault, ...modifier });
  }
  assert.equal(preventDefault.mock.callCount(), 0);
  assert.equal(navigation.assign.mock.callCount(), 0);
  await link.click({ button: 0, preventDefault });
  assert.equal(preventDefault.mock.callCount(), 1);
  assert.equal(navigation.assign.mock.calls[0].arguments[0], url);
  assert.equal(size.textContent, "45 MiB");
  assert.equal(fetch.mock.callCount(), 1);
});

test("a hung request is aborted and cannot block the fallback", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let signal;
  t.mock.method(globalThis, "fetch", (_, options) => {
    signal = options.signal;
    return new Promise(() => {});
  });
  const result = latestAsset();
  t.mock.timers.tick(3000);
  assert.equal(signal.aborted, true);
  assert.equal(await result, null);
});
