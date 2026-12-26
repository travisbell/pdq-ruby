# frozen_string_literal: true

require "fileutils"
require "pathname"
require "timeout"
require "tmpdir"

RSpec.describe Pdq do
  let(:fixture) { "spec/fixtures/test.jpeg" }
  let(:fixture_hash) { "31ab07638e54b8fc49bb6633b1449dc44ebb63f3934d9c5c6cb2678f935dc000" }

  around do |example|
    Dir.mktmpdir do |dir|
      @tmpdir = dir
      example.run
    end
  end

  def copy_fixture_to(name)
    File.join(@tmpdir, name).tap { |path| FileUtils.cp(fixture, path) }
  end

  it "has a version number" do
    expect(Pdq::VERSION).not_to be nil
  end

  it "has a pdq_hash method" do
    expect(Pdq.respond_to?(:pdq_hash)).to be true
  end

  it "returns an array of two elements, representing the hash and quality" do
    output = Pdq.pdq_hash(fixture)
    expect(output.size).to eq(2)

    hash, quality = output
    expect(hash).to eq(fixture_hash)
    expect(quality).to eq(1.0)
  end

  it "accepts a Pathname" do
    expect(Pdq.pdq_hash(Pathname.new(fixture))).to eq([fixture_hash, 1.0])
  end

  describe "supported formats" do
    # All made from the same 64x64 image. GIF differs as it's limited to 256 colours.
    %w[bmp png tiff webp].each do |format|
      it "hashes #{format}" do
        expect(Pdq.pdq_hash("spec/fixtures/small.#{format}").first).to eq("31bb4363ce46b8fc71bb6633b14499c46ebb66b3934d985c6cb2678f935d8000")
      end
    end

    it "hashes gif" do
      expect(Pdq.pdq_hash("spec/fixtures/small.gif").first).to eq("31bb01638e44b8fc79bb6633b144994c6ebb66b3934d99586cb267af935d8104")
    end
  end

  describe "format detection" do
    it "ignores an extension that doesn't match the contents" do
      expect(Pdq.pdq_hash(copy_fixture_to("jpeg.png"))).to eq([fixture_hash, 1.0])
    end

    it "handles a file without an extension" do
      expect(Pdq.pdq_hash(copy_fixture_to("jpeg"))).to eq([fixture_hash, 1.0])
    end
  end

  describe "errors" do
    it "raises Pdq::Error when the file doesn't exist" do
      expect { Pdq.pdq_hash(File.join(@tmpdir, "missing.jpg")) }
        .to raise_error(Pdq::Error, /Failed to open image/)
    end

    it "raises Pdq::Error when the file isn't an image" do
      path = File.join(@tmpdir, "text.jpg")
      File.write(path, "not an image")

      expect { Pdq.pdq_hash(path) }.to raise_error(Pdq::Error, /Failed to decode image/)
    end

    it "raises TypeError when not given a path" do
      expect { Pdq.pdq_hash(nil) }.to raise_error(TypeError)
    end
  end

  describe "threading" do
    it "lets other threads run while hashing" do
      count = 0
      counter = Thread.new { loop { count += 1 } }
      Thread.pass until count.positive?

      # If the GVL is held, the counter can't advance during a call. Look at the
      # smallest advance, as a thread switch just before a call can hide that.
      advances = Array.new(5) do
        before = count
        Pdq.pdq_hash(fixture)
        count - before
      end

      expect(advances.min).to be_positive
    ensure
      counter&.kill&.join
    end

    it "returns correct results when called concurrently" do
      results = Array.new(4) { Thread.new { Array.new(5) { Pdq.pdq_hash(fixture) } } }.flat_map(&:value)

      expect(results).to eq([[fixture_hash, 1.0]] * 20)
    end

    it "can be interrupted, and used again afterwards" do
      expect { Timeout.timeout(0.05) { loop { Pdq.pdq_hash(fixture) } } }.to raise_error(Timeout::Error)

      expect(Pdq.pdq_hash(fixture)).to eq([fixture_hash, 1.0])
    end
  end
end
