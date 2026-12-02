// Swift smoke test of the generated bindings (macOS host, not a phone):
//   scripts/build-bindings.sh --test uniffi   (runs it when swiftc exists)
//   usage: smoke <samples.f32> <sample_rate>
import Foundation

let args = CommandLine.arguments
guard args.count == 3, let sr = UInt32(args[2]) else {
    print("usage: smoke samples.f32 sample_rate")
    exit(2)
}
let data = try Data(contentsOf: URL(fileURLWithPath: args[1]))
let samples: [Float] = data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }

let r = try decodePcm(samples: samples, sampleRate: sr, configJson: "{\"beam\":16}")
print("batch: \(r.text) wpm=\(r.wpm ?? 0) status=\(r.status)")

let d = try StreamDecoder(sampleRate: sr, configJson: nil)
var finals = ""
var step = 0
while step < samples.count {
    let end = min(step + Int(sr) / 50, samples.count)
    for e in try d.push(samples: Array(samples[step..<end])) {
        if case let .final(_, text, _) = e { finals += text }
    }
    step = end
}
for e in try d.flush() {
    if case let .final(_, text, _) = e { finals += text }
}
print("stream: \(finals)")

do {
    _ = try decodePcm(samples: [], sampleRate: 8000, configJson: "{\"bogus\":1}")
    print("error: no exception")
    exit(1)
} catch MorseError.Config(let msg) {
    print("config error: \(msg)")
}
let chans = try decodePcmChannels(samples: samples, sampleRate: sr, configJson: nil)
print("channels: \(chans.map { "\($0.freqHz) Hz: \($0.result.text)" })")
let packs = try loadedPacks()
let shown = try d.text()
let ok = r.text == finals && finals == shown && chans.first?.result.text == r.text && packs.first?.id == "en"
exit(ok ? 0 : 1)
