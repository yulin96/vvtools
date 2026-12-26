cask "vvtools" do
  version "0.1.7"
  sha256 "ee1662d1204cc581eed981cef9f29a7cca6d694860b6917569125534e35668f4"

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
