package com.example.opennotes.ui.update

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.SystemUpdate
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.data.update.UpdateState

/**
 * Next to the sync icon while a newer release is known (decision 0023); opens Settings at the
 * update section, where the user starts the update. Nothing otherwise.
 */
@Composable
fun UpdateIndicator() {
    val updates = (LocalContext.current.applicationContext as OpenNotesApp).updates
    val state by updates.state.collectAsStateWithLifecycle()
    val shown = when (val s = state) {
        is UpdateState.Available, is UpdateState.Downloading, is UpdateState.Installing,
        is UpdateState.NeedsConfirmation -> true
        is UpdateState.Failed -> s.info != null
        else -> false
    }
    if (!shown) return
    IconButton(onClick = updates::requestOpen) {
        Icon(Icons.Outlined.SystemUpdate, "Update available", tint = MaterialTheme.colorScheme.primary)
    }
}
