class AgentGuidance < Formula
  desc "Ultra-fast, zero-overhead Rust MCP server for AI agent steering"
  homepage "https://github.com/JunMystery/Agent-Guidance"
  version "2.1.1"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/JunMystery/Agent-Guidance/releases/download/v2.1.1/agent-guidance-macos-aarch64.tar.gz"
      sha256 "PLACEHOLDER_MACOS_AARCH64"
    else
      url "https://github.com/JunMystery/Agent-Guidance/releases/download/v2.1.1/agent-guidance-macos-x86_64.tar.gz"
      sha256 "PLACEHOLDER_MACOS_X86_64"
    end
  end

  on_linux do
    url "https://github.com/JunMystery/Agent-Guidance/releases/download/v2.1.1/agent-guidance-linux-x86_64.tar.gz"
    sha256 "PLACEHOLDER_LINUX_X86_64"
  end

  def install
    bin.install "agent-guidance"
  end

  def post_install
    system "#{bin}/agent-guidance", "--setup"
  end

  test do
    system "#{bin}/agent-guidance", "--verify-setup"
  end
end
