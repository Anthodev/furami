cask "furami" do
  # Release bump: update `version` and `sha256` together from the
  # `SHA256SUMS` file published with that release.
  version "2.7.3"
  sha256 "43a072a4edeea58c8963cc854e1e191eea32a6cbf114d88ec704868dcfc980e9"

  url "https://github.com/Anthodev/furami/releases/download/v#{version}/Furami-v#{version}-Linux-x64.AppImage"
  name "Furami"
  desc "Low-latency capture-card viewer for game consoles"
  homepage "https://github.com/Anthodev/furami"

  depends_on arch: :x86_64
  depends_on :linux

  app_image "Furami-v#{version}-Linux-x64.AppImage", target: "Furami.AppImage"
end
