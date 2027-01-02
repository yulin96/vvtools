cask "vvtools" do
  version "0.1.10"
  sha256 "e263ed82d131a6d6222f2557e8e7cc91f68ad854ccb8d48b5431e59c706787d5"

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
