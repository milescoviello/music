// Renders the phone's visualiser programs from two compiled Metal libraries at fixed made-up
// inputs, as VisualizerRenderer.swift draws them (one triangle from `viz_vertex`, each
// program's `viz_` fragment function, the four textures in the app's formats, the uniforms,
// a BGRA8 target cleared to transparent with no blending), and compares them pixel by pixel.
//
//     swift metal.swift REFERENCE.metallib CANDIDATE.metallib
//
// Prints, per program, how many pixels of its frames differ and by how much, and fails
// when any does. `compare.sh` builds the two libraries from two folders of .metal files.

import Foundation
import Metal

struct Uniforms {
    var resolution: SIMD2<Float>
    var time: Float
    var progress: Float
    var crossfade: Float
    var pixelRatio: Float
    var frequencyHistoryIndex: Float
    var unused: Float = 0
}

// Width, height, seconds, progress, crossfade, pixel ratio: as frames.py has them.
let cases: [(Int, Int, Float, Float, Float, Float)] = [
    (640, 360, 0.0, 0.0, 0.0, 1.0),
    (640, 360, 2.5, 0.37, 0.0, 1.0),
    (640, 360, 17.25, 0.52, 0.6, 2.0),
    (360, 640, 123.4, 0.91, 0.25, 2.0),
    (512, 512, 1000.75, 0.13, 1.0, 1.5),
]
let paletteSize = 32, bands = 64, historyRows = 32, loudnessTexels = 128

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(2)
}

guard CommandLine.arguments.count == 3 else { fail("usage: metal.swift REFERENCE.metallib CANDIDATE.metallib") }
guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
    fail("No Metal device.")
}

func texture(_ format: MTLPixelFormat, _ width: Int, _ height: Int) -> MTLTexture {
    let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: format, width: width, height: height, mipmapped: false)
    descriptor.usage = .shaderRead
    descriptor.storageMode = .shared
    guard let made = device.makeTexture(descriptor: descriptor) else { fail("Could not make a texture.") }
    return made
}

func fill(_ target: MTLTexture, halves values: [Float], width: Int, height: Int) {
    let packed = values.map { Float16($0) }
    packed.withUnsafeBytes { bytes in
        target.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0,
                       withBytes: bytes.baseAddress!, bytesPerRow: width * 2)
    }
}

/// Made-up textures that move with time, as frames.py makes them.
func inputs(time t: Float) -> [MTLTexture] {
    var palette = [UInt8](repeating: 0, count: 2 * paletteSize * 4)
    for row in 0..<2 {
        for i in 0..<paletteSize {
            let x: Double = Double(i) / Double(paletteSize - 1)
            let r: Double = Double(row)
            let base = (row * paletteSize + i) * 4
            let angle: Double = 6.28 * x
            let red: Double = 0.5 + 0.5 * sin(angle + r * 1.3)
            let green: Double = 0.5 + 0.5 * sin(angle + 2.1 + r)
            let blue: Double = 0.5 + 0.5 * sin(angle + 4.2 - r)
            palette[base] = UInt8(255 * red)
            palette[base + 1] = UInt8(255 * green)
            palette[base + 2] = UInt8(255 * blue)
            palette[base + 3] = 255
        }
    }
    let paletteTexture = texture(.rgba8Unorm, paletteSize, 2)
    palette.withUnsafeBytes { bytes in
        paletteTexture.replace(region: MTLRegionMake2D(0, 0, paletteSize, 2), mipmapLevel: 0,
                               withBytes: bytes.baseAddress!, bytesPerRow: paletteSize * 4)
    }
    let amplitude: [Float] = (0..<bands).map { b in
        let band = Float(b)
        let wave: Float = sin(band * 0.37 + t * 1.9) * exp(-band / 70.0)
        return 0.5 + 0.45 * wave
    }
    let peaks: [Float] = amplitude.enumerated().map { b, a in
        let lift: Float = 0.08 + 0.05 * cos(Float(b) * 0.21 + t)
        return min(1.0, a + lift)
    }
    let frequencies = texture(.r16Float, bands, 2)
    fill(frequencies, halves: amplitude + peaks, width: bands, height: 2)
    let now: [Float] = (0..<loudnessTexels).map { x in 0.5 + 0.4 * sin(Float(x) * 0.11 + t * 0.7) }
    let before: [Float] = (0..<loudnessTexels).map { x in 0.5 + 0.4 * sin(Float(x) * 0.13 + t * 0.5 + 1.0) }
    let loud = now + before
    let loudness = texture(.r16Float, loudnessTexels, 2)
    fill(loudness, halves: loud, width: loudnessTexels, height: 2)
    var rows: [Float] = []
    for row in 0..<historyRows {
        let when: Float = t - Float(row) * 0.05
        rows += (0..<bands).map { b in 0.5 + 0.45 * sin(Float(b) * 0.37 + when * 1.9) }
    }
    let history = texture(.r16Float, bands, historyRows)
    fill(history, halves: rows, width: bands, height: historyRows)
    return [paletteTexture, frequencies, loudness, history]
}

func library(_ path: String) -> MTLLibrary {
    do { return try device.makeLibrary(URL: URL(fileURLWithPath: path)) } catch { fail("\(path): \(error)") }
}

/// Each case's pixels, BGRA8, rows from the top.
func render(_ library: MTLLibrary, _ function: String) -> [[UInt8]] {
    let descriptor = MTLRenderPipelineDescriptor()
    descriptor.vertexFunction = library.makeFunction(name: "viz_vertex")
    descriptor.fragmentFunction = library.makeFunction(name: function)
    descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
    guard descriptor.vertexFunction != nil, descriptor.fragmentFunction != nil,
          let pipeline = try? device.makeRenderPipelineState(descriptor: descriptor)
    else { fail("\(function): no pipeline") }
    return cases.map { width, height, time, progress, crossfade, ratio in
        let targetDescriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgra8Unorm, width: width, height: height, mipmapped: false)
        targetDescriptor.usage = .renderTarget
        targetDescriptor.storageMode = .private
        let target = device.makeTexture(descriptor: targetDescriptor)!
        let readBack = device.makeBuffer(length: width * height * 4, options: .storageModeShared)!
        var uniforms = Uniforms(resolution: SIMD2(Float(width), Float(height)), time: time, progress: progress,
                                crossfade: crossfade, pixelRatio: ratio, frequencyHistoryIndex: 7)
        let textures = inputs(time: time)
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = target
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 0)
        pass.colorAttachments[0].storeAction = .store
        let commands = queue.makeCommandBuffer()!
        let encoder = commands.makeRenderCommandEncoder(descriptor: pass)!
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentBytes(&uniforms, length: MemoryLayout<Uniforms>.stride, index: 0)
        for (index, texture) in textures.enumerated() {
            encoder.setFragmentTexture(texture, index: index)
        }
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        encoder.endEncoding()
        let blit = commands.makeBlitCommandEncoder()!
        blit.copy(from: target, sourceSlice: 0, sourceLevel: 0, sourceOrigin: MTLOrigin(x: 0, y: 0, z: 0),
                  sourceSize: MTLSize(width: width, height: height, depth: 1), to: readBack,
                  destinationOffset: 0, destinationBytesPerRow: width * 4, destinationBytesPerImage: width * height * 4)
        blit.endEncoding()
        commands.commit()
        commands.waitUntilCompleted()
        return Array(UnsafeBufferPointer(start: readBack.contents().assumingMemoryBound(to: UInt8.self), count: width * height * 4))
    }
}

let reference = library(CommandLine.arguments[1])
let candidate = library(CommandLine.arguments[2])
let programs = Set(reference.functionNames + candidate.functionNames).filter { $0.hasPrefix("viz_") && $0 != "viz_vertex" }.sorted()
var differing = 0
for program in programs {
    guard reference.functionNames.contains(program), candidate.functionNames.contains(program) else {
        print("\(program): only in the \(reference.functionNames.contains(program) ? "reference" : "candidate")")
        differing += 1
        continue
    }
    let a = render(reference, program), b = render(candidate, program)
    var pixels = 0, largest = 0, total = 0
    for (frameA, frameB) in zip(a, b) {
        total += frameA.count / 4
        for p in stride(from: 0, to: frameA.count, by: 4) {
            var differs = false
            for c in 0..<4 {
                let d = abs(Int(frameA[p + c]) - Int(frameB[p + c]))
                if d > 0 { differs = true; largest = max(largest, d) }
            }
            if differs { pixels += 1 }
        }
    }
    print("\(program): \(pixels) of \(total) pixels differ" + (pixels > 0 ? ", by up to \(largest)/255" : ""))
    if pixels > 0 { differing += 1 }
}
exit(differing > 0 ? 1 : 0)
