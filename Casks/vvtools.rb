cask "vvtools" do
  version "0.1.6"
  sha256 "e569417e4012448f101813f198e44a8f153f29475ed76970e5888a3095d1791a"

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
