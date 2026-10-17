package com.example.opennotes.ui.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/** Asks for the notes password; [onSubmit] returns whether it was correct. */
@Composable
fun PasswordDialog(
    title: String = "Enter notes password",
    hint: String?,
    onDismiss: () -> Unit,
    onSubmit: suspend (String) -> Boolean,
) {
    var password by remember { mutableStateOf("") }
    var error by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val submit = {
        if (!busy && password.isNotEmpty()) {
            busy = true
            scope.launch {
                error = !onSubmit(password)
                busy = false
            }
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.Lock, null) },
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it; error = false },
                    singleLine = true,
                    label = { Text("Password") },
                    isError = error,
                    supportingText = {
                        when {
                            error -> Text("Wrong password" + (hint?.let { ". Hint: $it" } ?: ""))
                            hint != null -> Text("Hint: $hint")
                        }
                    },
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submit() }),
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(focus),
                )
            }
        },
        confirmButton = { TextButton(onClick = { submit() }, enabled = !busy && password.isNotEmpty()) { Text("OK") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Creates (or changes) the notes password. */
@Composable
fun SetPasswordDialog(
    title: String = "Set notes password",
    onDismiss: () -> Unit,
    onConfirm: (password: String, hint: String?) -> Unit,
) {
    var password by remember { mutableStateOf("") }
    var verify by remember { mutableStateOf("") }
    var hint by remember { mutableStateOf("") }
    val mismatch = verify.isNotEmpty() && verify != password
    val valid = password.length >= 4 && password == verify
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Outlined.Lock, null) },
        title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    "Locked notes are encrypted with this password. If you forget it, locked notes can’t be recovered.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    singleLine = true,
                    label = { Text("Password") },
                    supportingText = { if (password.isNotEmpty() && password.length < 4) Text("At least 4 characters") },
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Next),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = verify,
                    onValueChange = { verify = it },
                    singleLine = true,
                    label = { Text("Verify") },
                    isError = mismatch,
                    supportingText = { if (mismatch) Text("Passwords don’t match") },
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Next),
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = hint,
                    onValueChange = { hint = it },
                    singleLine = true,
                    label = { Text("Hint (optional)") },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { onConfirm(password, hint.ifBlank { null }) }, enabled = valid) { Text("Set password") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
