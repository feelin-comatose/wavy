package app.wavy.android.player

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import app.wavy.android.data.Peq
import app.wavy.android.data.Settings
import app.wavy.android.data.Store
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs
import kotlin.math.sign
import kotlin.math.tanh

/**
 * The equalizer inside ExoPlayer's audio sink: the 10 bands, then the parametric filters (data/Peq.kt), the preamp
 * and a soft limiter, the same chain as the desktop's native/src/fx.rs. It follows the settings as they change
 * (read from Store on every buffer); with nothing to do it copies the audio through.
 */
@OptIn(UnstableApi::class)
class EqProcessor : BaseAudioProcessor() {
    private var rate = 0
    private var ch = 0
    private var float = false
    /** the settings the filters were built for (identity: Store hands out a new object on every change) */
    private var built: Settings? = null
    private var filters: List<Peq.Biquad> = emptyList()
    private var pre = 1f
    /** per filter, per channel: x1, x2, y1, y2 */
    private var state = Array(0) { DoubleArray(0) }

    override fun onConfigure(input: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat {
        if (input.encoding != C.ENCODING_PCM_16BIT && input.encoding != C.ENCODING_PCM_FLOAT) return AudioProcessor.AudioFormat.NOT_SET
        rate = input.sampleRate; ch = input.channelCount; float = input.encoding == C.ENCODING_PCM_FLOAT
        built = null
        return input
    }

    private fun rebuild(s: Settings) {
        val keep = filters.size
        filters = Peq.chain(s, rate.toDouble())
        pre = Peq.preamp(s)
        if (filters.size != keep || state.size != filters.size) state = Array(filters.size) { DoubleArray(4 * ch) }
        built = s
    }

    override fun queueInput(input: ByteBuffer) {
        val bytes = input.remaining()
        if (bytes == 0) return
        val s = Store.lib.value.settings
        if (s !== built) rebuild(s)
        val out = replaceOutputBuffer(bytes)
        if (filters.isEmpty() && pre == 1f) { out.put(input); out.flip(); return }
        input.order(ByteOrder.nativeOrder()); out.order(ByteOrder.nativeOrder())
        val frames = bytes / ((if (float) 4 else 2) * ch)
        repeat(frames) {
            for (c in 0 until ch) {
                var x = if (float) input.getFloat().toDouble() else input.getShort() / 32768.0
                for ((i, f) in filters.withIndex()) {
                    val st = state[i]; val k = c * 4
                    val y = f.b0 * x + f.b1 * st[k] + f.b2 * st[k + 1] - f.a1 * st[k + 2] - f.a2 * st[k + 3]
                    st[k + 1] = st[k]; st[k] = x; st[k + 3] = st[k + 2]; st[k + 2] = y
                    x = y
                }
                var y = (x * pre).toFloat()
                // soft limiting: louder than 0.9 is smoothly pressed toward 1.0 (boosted bands don't crackle)
                if (abs(y) > 0.9f) y = sign(y) * (0.9f + 0.1f * tanh((abs(y) - 0.9f) / 0.1f))
                if (float) out.putFloat(y) else out.putShort((y * 32767f).toInt().coerceIn(-32768, 32767).toShort())
            }
        }
        out.flip()
    }

    override fun onFlush() { for (s in state) s.fill(0.0) }
    override fun onReset() { built = null; filters = emptyList(); state = Array(0) { DoubleArray(0) } }
}
