package com.example.opennotes.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.example.opennotes.StartState
import com.example.opennotes.ui.common.PasswordDialog

/** Shown while the encrypted data is being opened, or when the recovery password is needed. */
@Composable
fun StartScreen(state: StartState, onPassword: suspend (String) -> Boolean, hint: String?) {
    Surface(color = MaterialTheme.colorScheme.surface, modifier = Modifier.fillMaxSize()) {
        Column(
            Modifier
                .fillMaxSize()
                .padding(32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            when (state) {
                is StartState.Loading -> {
                    CircularProgressIndicator()
                    Text(state.message, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(top = 16.dp))
                }
                StartState.NeedsPassword -> {
                    Icon(Icons.Outlined.Lock, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(48.dp))
                    Text(
                        "Your notes are encrypted, but this device can no longer open them automatically " +
                            "(for example after restoring a phone backup). Enter your encryption password once.",
                        textAlign = TextAlign.Center,
                        style = MaterialTheme.typography.bodyLarge,
                        modifier = Modifier.padding(top = 16.dp),
                    )
                    PasswordDialog(title = "Encryption password", hint = hint, dismissible = false, onDismiss = {}, onSubmit = onPassword)
                }
                is StartState.Failed -> {
                    Icon(Icons.Outlined.ErrorOutline, null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(48.dp))
                    Text(
                        "Your notes could not be opened.\n${state.message}",
                        textAlign = TextAlign.Center,
                        style = MaterialTheme.typography.bodyLarge,
                        modifier = Modifier.padding(top = 16.dp),
                    )
                }
                StartState.Ready -> {}
            }
        }
    }
}
