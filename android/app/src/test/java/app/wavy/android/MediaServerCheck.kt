package app.wavy.android

import android.net.Uri
import androidx.media3.datasource.DataSpec
import app.wavy.android.data.Store
import app.wavy.android.data.Subsonic
import app.wavy.android.data.Track
import app.wavy.android.player.Media
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.nio.file.Files

@RunWith(RobolectricTestRunner::class)
class MediaServerCheck {
    @androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
    @Test fun serverSongsResolveToTheStream() {
        Store.initForTest(Files.createTempDirectory("m").toFile())
        val t = Track(id = "sub_abc", type = "subsonic", url = "subsonic:a b/ü.flac", title = "x")
        val uri = Media.uriOf(t)
        assertEquals("wavy://sub/a%20b%2F%C3%BC?k=sub_abc", uri)
        val noServer = runCatching { Media.resolve(DataSpec(Uri.parse(uri))) }
        assertTrue(noServer.exceptionOrNull() is java.io.IOException)
        val srv = app.wavy.android.data.SubsonicServer("https://m.example", "me", "s1", Subsonic.token("pw", "s1"))
        Store.settings { it.copy(subsonic = srv) }
        assertEquals(Subsonic.streamUrl(srv, "a b/ü"), Media.resolve(DataSpec(Uri.parse(uri))).uri.toString())
    }
}
