package com.example.opennotes.ui.sync

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.ContextWrapper
import android.os.PersistableBundle
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricManager.Authenticators.BIOMETRIC_STRONG
import androidx.biometric.BiometricManager.Authenticators.DEVICE_CREDENTIAL
import androidx.biometric.BiometricPrompt
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import com.example.opennotes.ffi.qrMatrix
import com.example.opennotes.ui.theme.DEFAULT_COLOR_THEME
import com.example.opennotes.ui.theme.colorTheme
import kotlinx.coroutines.delay

/** A QR code, always dark on light (palette colors), with a quiet zone. */
@Composable
fun QrCode(payload: String, size: Dp = 240.dp) {
    val matrix = remember(payload) { runCatching { qrMatrix(payload) }.getOrNull() } ?: return
    val palette = colorTheme(DEFAULT_COLOR_THEME).light
    val dark = palette.onSurface
    val light = palette.surfaceContainerLowest
    Canvas(
        Modifier
            .size(size)
            .background(light, RoundedCornerShape(12.dp)),
    ) {
        val width = matrix.width.toInt()
        val cells = width + 8
        val cell = this.size.minDimension / cells
        for ((i, on) in matrix.modules.withIndex()) {
            if (on) {
                val x = (i % width + 4) * cell
                val y = (i / width + 4) * cell
                drawRect(dark, Offset(x, y), Size(cell + 0.5f, cell + 0.5f))
            }
        }
    }
}

/** "4:12" until [expiresAt] (Unix ms); calls [onExpired] once at zero. */
@Composable
fun Countdown(expiresAt: Long, onExpired: () -> Unit) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(expiresAt) {
        while (true) {
            now = System.currentTimeMillis()
            if (now >= expiresAt) {
                onExpired()
                break
            }
            delay(1000)
        }
    }
    val seconds = ((expiresAt - now).coerceAtLeast(0) + 999) / 1000
    Text(
        if (seconds > 0) "Valid for %d:%02d".format(seconds / 60, seconds % 60) else "The code has expired.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** The code under the QR code, e.g. `K7QM-4XPA`. */
@Composable
fun PairingCodeText(code: String) {
    Text(
        code,
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Bold,
        fontSize = 32.sp,
        letterSpacing = 3.sp,
    )
}

/**
 * The 12 words of a recovery passphrase, shown once. [onDone] is enabled after the user ticked
 * that they saved it.
 */
@Composable
fun PassphraseCard(words: List<String>, regenerated: Boolean, onDone: () -> Unit) {
    val context = LocalContext.current
    var saved by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            "Write these 12 words down and keep them in a safe place. They are shown only now. " +
                "You need them only if all your devices are lost – other devices join with a code.",
            style = MaterialTheme.typography.bodyMedium,
        )
        if (regenerated) {
            Text(
                "The old passphrase no longer works.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Column(
            Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surfaceContainerHighest, RoundedCornerShape(12.dp))
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            for (row in 0 until (words.size + 1) / 2) {
                Row {
                    for (column in 0..1) {
                        val i = column * ((words.size + 1) / 2) + row
                        Text(
                            words.getOrNull(i)?.let { "%2d  %s".format(i + 1, it) }.orEmpty(),
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodyLarge,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
        OutlinedButton(onClick = {
            copySensitive(context, words.joinToString(" "))
            copied = true
        }) { Text(if (copied) "Copied" else "Copy") }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(saved, { saved = it })
            Text("I have saved my passphrase in a safe place", style = MaterialTheme.typography.bodyMedium)
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            Button(onClick = onDone, enabled = saved) { Text("Done") }
        }
    }
}

/** Copies text marked as sensitive, so Android does not preview it. */
fun copySensitive(context: Context, text: String) {
    val clip = ClipData.newPlainText("Recovery passphrase", text)
    clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    ContextCompat.getSystemService(context, ClipboardManager::class.java)?.setPrimaryClip(clip)
}

private tailrec fun Context.fragmentActivity(): FragmentActivity? = when (this) {
    is FragmentActivity -> this
    is ContextWrapper -> baseContext.fragmentActivity()
    else -> null
}

/**
 * Asks for the fingerprint or the screen lock (PIN, pattern, password) before [action]
 * (decision 0011: showing a new passphrase, regenerating, removing devices, the administrator role).
 * Without any screen lock it runs [action] directly – the confirmation dialogs still apply.
 */
fun confirmWithDeviceLock(context: Context, title: String, action: () -> Unit) {
    val activity = context.fragmentActivity() ?: return action()
    val authenticators = BIOMETRIC_STRONG or DEVICE_CREDENTIAL
    if (BiometricManager.from(activity).canAuthenticate(authenticators) != BiometricManager.BIOMETRIC_SUCCESS) {
        return action()
    }
    val prompt = BiometricPrompt(
        activity,
        ContextCompat.getMainExecutor(activity),
        object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = action()
        },
    )
    prompt.authenticate(
        BiometricPrompt.PromptInfo.Builder()
            .setTitle(title)
            .setSubtitle("Confirm it's you")
            .setAllowedAuthenticators(authenticators)
            .build(),
    )
}
