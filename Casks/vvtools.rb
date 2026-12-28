cask "vvtools" do
  version "0.1.8"
  sha256 "f6f2b5ac65af08a5962a482462474c79d481749df8967c7ef9d6881c2311a95c"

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
