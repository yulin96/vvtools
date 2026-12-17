cask "vvtools" do
  version "0.1.3"
  sha256 "1ac86fe1b92fc5ea0c70b5e9d2436c2324ca9f9bdcbb55dbcc2a29ce21201276"

  url "https://github.com/yulin96/vvtools/releases/download/v#{version}/vvtools-#{version}-arm64.dmg"
  name "VVTools"
  desc "Cross-platform batch media conversion and compression utility"
  homepage "https://github.com/yulin96/vvtools"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64

  app "VVTools.app"

  postflight_steps do
    run "/usr/bin/xattr",
        args: ["-dr", "com.apple.quarantine", "{{appdir}}/VVTools.app"]
  end

  zap trash: "~/Library/Application Support/VVTools"
end
