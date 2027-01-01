import AVFoundation
import CoreAudio
import os

/// A call with headphones: one voice only into `loopback`, which is the microphone, and the others only from
/// the default output.
///
/// RYM hears everything that any app plays, so also what a test plays into `loopback`. But of an app that
/// plays on two devices at once it hears the sum. So the voice also goes to the default output, upside
/// down, and the sum has nothing of it.
final class Call {
    private let microphone: [Float]
    private let others: [Float]
    private var device = AudioObjectID(0)
    private var callback: AudioDeviceIOProcID?
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State {
        var sample = 0.0
        var first: Moment?
        var last: Moment?
    }

    /// Which second of the sound was heard when, in seconds since 1970.
    struct Moment {
        let time: Double
        let second: Double
    }

    init(microphone: URL, others: URL? = nil, on loopback: AudioObjectID) throws {
        func samples(_ url: URL) throws -> [Float] {
            let file = try AVAudioFile(forReading: url)
            try check("\(url.lastPathComponent) has 16 kHz", file.processingFormat.sampleRate == 16_000)
            let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length))!
            try file.read(into: buffer)
            return Array(UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))
        }
        (self.microphone, self.others) = (try samples(microphone), try others.map(samples) ?? [])
        let output = audio(system, kAudioHardwarePropertyDefaultOutputDevice, AudioObjectID(0)) ?? 0
        try check("the output is not the microphone", output != loopback)
        let parts = [output, loopback].map { [kAudioSubDeviceUIDKey: text($0, kAudioDevicePropertyDeviceUID)] }
        let description: [String: Any] = [
            kAudioAggregateDeviceNameKey: "RYM test call", kAudioAggregateDeviceUIDKey: UUID().uuidString,
            kAudioAggregateDeviceIsPrivateKey: true, kAudioAggregateDeviceSubDeviceListKey: parts,
        ]
        try check(
            "a device for both", AudioHardwareCreateAggregateDevice(description as CFDictionary, &device) == noErr)
        pump(0.5)
    }

    deinit {
        pause()
        AudioHardwareDestroyAggregateDevice(device)
    }

    var length: Double { Double(max(microphone.count, others.count)) / 16_000 }
    var second: Double { state.withLock { $0.sample / 16_000 } }

    func rewind() { state.withLock { $0.sample = 0 } }

    func play() throws {
        let step = 16_000 / (audio(device, kAudioDevicePropertyNominalSampleRate, 0.0) ?? 48_000)
        let (microphone, others, state) = (microphone, others, state)
        state.withLock { ($0.first, $0.last) = (nil, nil) }
        let status = AudioDeviceCreateIOProcIDWithBlock(&callback, device, nil) { now, _, _, output, time in
            let buffers = UnsafeMutableAudioBufferListPointer(output)
            for buffer in buffers { memset(buffer.mData, 0, Int(buffer.mDataByteSize)) }
            guard buffers.count == 2 else { return }
            let start = state.withLock { $0.sample }
            let frames = Int(buffers[0].mDataByteSize) / 4 / Int(buffers[0].mNumberChannels)
            func at(_ samples: [Float], _ place: Double) -> Float {
                let index = Int(place)
                guard index + 1 < samples.count else { return 0 }
                let part = Float(place - Double(index))
                return samples[index] * (1 - part) + samples[index + 1] * part
            }
            for (buffer, isMicrophone) in zip(buffers, [false, true]) {
                let (channels, data) = (Int(buffer.mNumberChannels), buffer.mData!.assumingMemoryBound(to: Float.self))
                for frame in 0..<frames {
                    let place = start + Double(frame) * step
                    let voice = at(microphone, place)
                    let sample = isMicrophone ? voice : at(others, place) - voice
                    for channel in 0..<channels { data[frame * channels + channel] = sample }
                }
            }
            let ahead = Double(AudioConvertHostTimeToNanos(time.pointee.mHostTime))
                - Double(AudioConvertHostTimeToNanos(mach_absolute_time()))
            let moment = Moment(time: Date().timeIntervalSince1970 + ahead / 1e9, second: start / 16_000)
            state.withLock {
                $0.sample = start + Double(frames) * step
                $0.first = $0.first ?? moment
                $0.last = moment
            }
        }
        try check("the call can play", status == noErr && AudioDeviceStart(device, callback) == noErr)
    }

    /// Returns when it began, and the last moment.
    @discardableResult
    func pause() -> (from: Moment, to: Moment)? {
        guard let callback else { return nil }
        AudioDeviceStop(device, callback)
        AudioDeviceDestroyIOProcID(device, callback)
        self.callback = nil
        return state.withLock { state in state.first.flatMap { first in state.last.map { (first, $0) } } }
    }
}
