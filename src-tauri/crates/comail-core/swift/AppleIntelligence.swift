// C-ABI bridge from comail-core (Rust) to Apple's on-device Foundation
// Models (Apple Intelligence). Compiled into a static library by build.rs
// whenever the macOS SDK ships FoundationModels; every entry point checks
// availability at runtime so the binary still launches on older macOS and on
// Intel Macs (the framework is weak-linked and simply reports "unsupported").

import Foundation
import NaturalLanguage
#if canImport(FoundationModels)
import FoundationModels
#endif
#if canImport(Translation)
import Translation
#endif

/// `kind` values passed to the callback. Exactly one terminal kind (>= 1) is
/// delivered per request; `COMAIL_FM_DELTA` may precede it any number of times.
private let COMAIL_FM_DELTA: Int32 = 0
private let COMAIL_FM_DONE: Int32 = 1
private let COMAIL_FM_ERROR: Int32 = 2
private let COMAIL_FM_CONTEXT_EXCEEDED: Int32 = 3
private let COMAIL_FM_GUARDRAIL: Int32 = 4
private let COMAIL_FM_UNSUPPORTED_LANGUAGE: Int32 = 5

public typealias ComailFMCallback = @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<CChar>?) -> Void

/// Opaque Rust context pointer, only ever handed back to the callback.
private struct ContextBox: @unchecked Sendable {
    let raw: UnsafeMutableRawPointer?
}

private func emit(_ cb: ComailFMCallback, _ ctx: ContextBox, _ kind: Int32, _ text: String) {
    text.withCString { cb(ctx.raw, kind, $0) }
}

/// 0 available, 1 device not eligible (e.g. Intel Mac), 2 Apple Intelligence
/// turned off, 3 model still downloading, 4 macOS older than 26, 9 unknown.
@_cdecl("comail_fm_availability")
public func comail_fm_availability() -> Int32 {
#if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        switch SystemLanguageModel.default.availability {
        case .available:
            return 0
        case .unavailable(let reason):
            switch reason {
            case .deviceNotEligible: return 1
            case .appleIntelligenceNotEnabled: return 2
            case .modelNotReady: return 3
            @unknown default: return 9
            }
        }
    }
#endif
    return 4
}

/// Run one generation. `instructions` holds trusted system text; `prompt` the
/// user turn (including any untrusted email content). With `stream` != 0 the
/// callback receives incremental answer text as it's produced. The callback
/// may fire on any thread, after this function has returned.
@_cdecl("comail_fm_respond")
public func comail_fm_respond(
    _ instructions: UnsafePointer<CChar>,
    _ prompt: UnsafePointer<CChar>,
    _ stream: Int32,
    _ ctx: UnsafeMutableRawPointer?,
    _ cb: ComailFMCallback
) {
    let box = ContextBox(raw: ctx)
    let instructions = String(cString: instructions)
    let prompt = String(cString: prompt)
#if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        Task.detached {
            await respond(instructions: instructions, prompt: prompt, stream: stream != 0, ctx: box, cb: cb)
        }
        return
    }
#endif
    emit(cb, box, COMAIL_FM_ERROR, "Apple Intelligence requires macOS 26 or later")
}

#if canImport(FoundationModels)
@available(macOS 26.0, *)
private func respond(
    instructions: String,
    prompt: String,
    stream: Bool,
    ctx: ContextBox,
    cb: ComailFMCallback
) async {
    // Mail is full of content the default guardrails over-flag when merely
    // summarized or replied to; the permissive mode still blocks harmful output.
    let model = SystemLanguageModel(guardrails: .permissiveContentTransformations)
    let session = instructions.isEmpty
        ? LanguageModelSession(model: model)
        : LanguageModelSession(model: model, instructions: instructions)
    do {
        if stream {
            // Snapshots carry the cumulative text; forward only what's new.
            var sent = ""
            for try await snapshot in session.streamResponse(to: prompt) {
                let full = snapshot.content
                if full.hasPrefix(sent) {
                    let delta = String(full.dropFirst(sent.count))
                    if !delta.isEmpty { emit(cb, ctx, COMAIL_FM_DELTA, delta) }
                }
                sent = full
            }
            emit(cb, ctx, COMAIL_FM_DONE, sent)
        } else {
            let response = try await session.respond(to: prompt)
            emit(cb, ctx, COMAIL_FM_DONE, response.content)
        }
    } catch let error as LanguageModelSession.GenerationError {
        switch error {
        case .exceededContextWindowSize:
            emit(cb, ctx, COMAIL_FM_CONTEXT_EXCEEDED, error.localizedDescription)
        case .guardrailViolation, .refusal:
            emit(cb, ctx, COMAIL_FM_GUARDRAIL, error.localizedDescription)
        case .unsupportedLanguageOrLocale:
            emit(cb, ctx, COMAIL_FM_UNSUPPORTED_LANGUAGE, error.localizedDescription)
        default:
            emit(cb, ctx, COMAIL_FM_ERROR, error.localizedDescription)
        }
    } catch {
        emit(cb, ctx, COMAIL_FM_ERROR, error.localizedDescription)
    }
}
#endif

// MARK: - Language detection and on-device translation

/// Detect the dominant language of `text` with Apple's on-device
/// NaturalLanguage recognizer (no model download, no network). Writes the
/// BCP-47 code (e.g. "fr", "zh-Hans") into `out` and returns the confidence
/// in thousandths, or -1 when undetermined.
@_cdecl("comail_nl_detect")
public func comail_nl_detect(
    _ text: UnsafePointer<CChar>,
    _ out: UnsafeMutablePointer<CChar>,
    _ cap: Int32
) -> Int32 {
    // NaturalLanguage's recognizer is macOS 10.14+; the app's minimum is
    // lower (Tauri's 10.13), and swiftc rejects the unguarded call there.
    guard #available(macOS 10.14, *) else { return -1 }
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(String(cString: text))
    guard let lang = recognizer.dominantLanguage, lang != .undetermined else { return -1 }
    let confidence = recognizer.languageHypotheses(withMaximum: 1)[lang] ?? 0
    let code = lang.rawValue
    guard code.utf8.count + 1 <= Int(cap) else { return -1 }
    _ = code.withCString { strcpy(out, $0) }
    return Int32((confidence * 1000).rounded())
}

/// Translation kinds beyond the shared ones: the pair isn't downloaded on this
/// Mac (System Settings > General > Language & Region > Translation Languages),
/// or the pair / OS isn't supported at all. Either way Rust falls back to the
/// configured AI model.
private let COMAIL_TR_NOT_INSTALLED: Int32 = 6
private let COMAIL_TR_UNSUPPORTED: Int32 = 7

/// Translate `text` from `source` to `target` (BCP-47 codes) with Apple's
/// on-device Translation framework. Paragraphs (split on blank lines) are
/// translated one by one and each is emitted as a DELTA, so the reader sees
/// the email fill in; DONE carries the whole translation. Never downloads a
/// language: an uninstalled pair reports NOT_INSTALLED right away.
@_cdecl("comail_tr_translate")
public func comail_tr_translate(
    _ text: UnsafePointer<CChar>,
    _ source: UnsafePointer<CChar>,
    _ target: UnsafePointer<CChar>,
    _ ctx: UnsafeMutableRawPointer?,
    _ cb: ComailFMCallback
) {
    let box = ContextBox(raw: ctx)
    let text = String(cString: text)
    let source = String(cString: source)
    let target = String(cString: target)
#if canImport(Translation)
    if #available(macOS 26.0, *) {
        Task.detached {
            await translateOnDevice(text: text, source: source, target: target, ctx: box, cb: cb)
        }
        return
    }
#endif
    emit(cb, box, COMAIL_TR_UNSUPPORTED, "On-device translation needs macOS 26 or later")
}

#if canImport(Translation)
@available(macOS 26.0, *)
private func translateOnDevice(
    text: String,
    source: String,
    target: String,
    ctx: ContextBox,
    cb: ComailFMCallback
) async {
    let from = Locale.Language(identifier: source)
    let to = Locale.Language(identifier: target)
    let status = await LanguageAvailability().status(from: from, to: to)
    switch status {
    case .installed:
        break
    case .supported:
        emit(cb, ctx, COMAIL_TR_NOT_INSTALLED, "The \(source) → \(target) language pack isn't downloaded")
        return
    default:
        emit(cb, ctx, COMAIL_TR_UNSUPPORTED, "On-device translation doesn't support \(source) → \(target)")
        return
    }
    let session = TranslationSession(installedSource: from, target: to)
    let paragraphs = text
        .components(separatedBy: "\n\n")
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
    var done: [String] = []
    do {
        for paragraph in paragraphs {
            let response = try await session.translate(paragraph)
            let piece = (done.isEmpty ? "" : "\n\n") + response.targetText
            done.append(response.targetText)
            emit(cb, ctx, COMAIL_FM_DELTA, piece)
        }
        emit(cb, ctx, COMAIL_FM_DONE, done.joined(separator: "\n\n"))
    } catch {
        emit(cb, ctx, COMAIL_FM_ERROR, error.localizedDescription)
    }
}
#endif
