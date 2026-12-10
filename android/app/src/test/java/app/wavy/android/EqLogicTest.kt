package app.wavy.android

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import app.wavy.android.data.Hifi
import app.wavy.android.data.PeqFilter
import app.wavy.android.data.Peq
import app.wavy.android.data.Store
import app.wavy.android.player.EqProcessor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import kotlin.math.PI
import kotlin.math.log10
import kotlin.math.sin
import kotlin.math.sqrt

/** The phone's equalizer (data/Peq.kt, player/EqProcessor.kt), checked against what the filters should do. */
class EqLogicTest {
    private val fs = 44100.0

    @Test fun peakingAndShelves() {
        val pk = Peq.peaking(1000.0, 1.0, 6.0, fs)
        assertEquals(6.0, pk.responseDb(1000.0, fs), 0.01)
        assertTrue(kotlin.math.abs(pk.responseDb(50.0, fs)) < 0.2)
        val ls = Peq.shelf(false, 200.0, 0.71, 6.0, fs)
        assertEquals(6.0, ls.responseDb(20.0, fs), 0.2)
        assertTrue(kotlin.math.abs(ls.responseDb(5000.0, fs)) < 0.2)
        val hs = Peq.shelf(true, 4000.0, 0.71, -6.0, fs)
        assertEquals(-6.0, hs.responseDb(18000.0, fs), 0.3)
        assertTrue(kotlin.math.abs(hs.responseDb(100.0, fs)) < 0.2)
    }

    @Test fun chainFollowsTheSettings() {
        val s = app.wavy.android.data.Settings()
        assertTrue(Peq.chain(s, fs).isEmpty())
        val bands = s.copy(eqOn = true, eq = listOf(3f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 2f))
        assertEquals(2, Peq.chain(bands, fs).size)
        // the band above the Nyquist margin is skipped at a low rate
        assertEquals(1, Peq.chain(bands, 22050.0).size)
        val peq = s.copy(hifi = Hifi(peq = listOf(PeqFilter(gain = 3f), PeqFilter(on = false, gain = 3f), PeqFilter(gain = 0f))))
        assertEquals(1, Peq.chain(peq, fs).size)
        assertTrue(Peq.chain(peq.copy(hifi = peq.hifi.copy(peqOn = false)), fs).isEmpty())
        // the preamp only applies while the equalizer does something
        assertEquals(1f, Peq.preamp(s.copy(hifi = Hifi(preamp = -6f))))
        assertEquals(0.501f, Peq.preamp(peq.copy(hifi = peq.hifi.copy(preamp = -6f))), 0.001f)
    }

    @Test fun exportReadsBack() {
        val f = listOf(PeqFilter(true, "ls", 105f, 5.5f, 0.7f), PeqFilter(false, "pk", 2532f, -3.1f, 2.06f), PeqFilter(true, "hs", 10000f, -2f, 0.7f))
        assertEquals(-6.5f to f, Peq.parseParametric(Peq.exportParametric(-6.5f, f)))
    }

    @Test fun indexAndSearch() {
        val text = "# Index\n- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990\n" +
            "- [Sennheiser HD 600](./crinacle/GRAS%2043AG-7%20over-ear/Sennheiser%20HD%20600) by crinacle on GRAS 43AG-7\n" +
            "- [Sennheiser HD 6XX (2020)](./oratory1990/over-ear/Sennheiser%20HD%206XX%20(2020)) by oratory1990\n- [bad](../x) by y\n"
        val list = Peq.parseIndex(text)
        assertEquals(3, list.size)
        assertEquals("Sennheiser HD 6XX (2020)", list[2].name)
        assertEquals("${Peq.AUTOEQ}/oratory1990/over-ear/Sennheiser%20HD%20600/Sennheiser%20HD%20600%20ParametricEQ.txt", list[0].url("ParametricEQ"))
        assertEquals(listOf("oratory1990"), Peq.search(list, "hd 600 oratory", 5).map { it.source })
        assertEquals(3, Peq.search(list, "sennheiser", 5).size)
        val fixed = Peq.parseFixedBand("Preamp: -7.5 dB\nFilter 1: ON PK Fc 31 Hz Gain 6.9 dB Q 1.41\nFilter 10: ON PK Fc 16000 Hz Gain -6.5 dB Q 1.41\n")!!
        assertEquals(-7.5f, fixed.first)
        assertEquals(6.9f, fixed.second[0]); assertEquals(-6.5f, fixed.second[9])
    }

    /** A 1 kHz tone through the processor: +6 dB at 1 kHz doubles it, nothing set leaves it as it was. */
    @Test fun processorBoostsTheBand() {
        Store.initForTest(Files.createTempDirectory("eq").toFile())
        fun run(): Double {
            val p = EqProcessor()
            p.configure(AudioProcessor.AudioFormat(44100, 2, C.ENCODING_PCM_16BIT))
            p.flush()
            val n = 44100
            val inp = ByteBuffer.allocateDirect(n * 4).order(ByteOrder.nativeOrder())
            repeat(n) { i -> val x = (sin(2 * PI * 1000 * i / 44100) * 0.25 * 32767).toInt().toShort(); inp.putShort(x); inp.putShort(x) }
            inp.flip()
            p.queueInput(inp)
            val out = p.output.order(ByteOrder.nativeOrder())
            var sum = 0.0; var k = 0
            while (out.remaining() >= 4) { val l = out.getShort() / 32768.0; out.getShort(); if (k++ > 4410) sum += l * l }
            return sqrt(sum / (k - 4411))
        }
        val flat = run()
        assertEquals(0.25 / sqrt(2.0), flat, 0.002)
        Store.settings { it.copy(hifi = Hifi(peq = listOf(PeqFilter(kind = "pk", freq = 1000f, gain = 6f, q = 1f)))) }
        assertEquals(6.0, 20 * log10(run() / flat), 0.1)
        // the preamp lowers it back
        Store.settings { it.copy(hifi = it.hifi.copy(preamp = -6f)) }
        assertEquals(0.0, 20 * log10(run() / flat), 0.1)
    }
}
