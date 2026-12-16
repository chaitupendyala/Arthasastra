package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/** Sign-in details passed in by the screenshot script (debug builds only). */
data class AutoSignIn(val server: String, val username: String, val password: String)

/**
 * First-run settings: where the server is and who you are. Signs in, or, on
 * a server with no account yet, creates it.
 */
@Composable
fun SetupScreen(auto: AutoSignIn? = null) {
    val model = LocalModel.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()
    var server by remember { mutableStateOf(model.session.server) }
    var username by remember { mutableStateOf(model.session.username) }
    var password by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var creating by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    // Reads the state each call, so it is current inside callbacks too.
    fun isReady() = server.isNotBlank() && username.isNotBlank() && password.isNotEmpty() && (!creating || confirm.isNotEmpty())

    fun submit() {
        if (busy || !isReady()) return
        busy = true
        error = null
        scope.launch {
            try {
                val status = model.api.status(server)
                if (status.setupRequired && !creating) {
                    // A brand-new server: ask for the password twice, then create the account.
                    creating = true
                    return@launch
                }
                val signIn = if (status.setupRequired) {
                    if (password != confirm) {
                        error = "The two passwords don't match."
                        return@launch
                    }
                    model.api.setup(server, username, password)
                } else {
                    model.api.login(server, username, password)
                }
                model.onSignedIn(server, signIn)
            } catch (e: Exception) {
                error = e.message ?: "Could not connect."
            } finally {
                busy = false
            }
        }
    }

    LaunchedEffect(auto) {
        if (auto != null) {
            server = auto.server
            username = auto.username
            password = auto.password
            submit()
        }
    }

    Surface(color = c.bg, modifier = Modifier.fillMaxSize()) {
        Column(
            Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 24.dp),
            verticalArrangement = Arrangement.Top,
        ) {
            Spacer(Modifier.height(32.dp))
            Text("अर्थ", fontSize = 44.sp, fontWeight = FontWeight.Bold, color = c.text)
            Text("Settings", fontSize = 30.sp, fontWeight = FontWeight.ExtraBold, color = c.text)
            Text("Connect this phone to your Arthaśāstṛ server.", color = c.muted, fontSize = 15.sp)

            Spacer(Modifier.height(24.dp))
            OutlinedTextField(
                value = server,
                onValueChange = { server = it; creating = false },
                label = { Text("Server address") },
                placeholder = { Text("https://my-pi.my-tailnet.ts.net") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next),
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(12.dp))
            OutlinedTextField(
                value = username,
                onValueChange = { username = it },
                label = { Text("Username") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Next),
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(12.dp))
            OutlinedTextField(
                value = password,
                onValueChange = { password = it },
                label = { Text("Password") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = if (creating) ImeAction.Next else ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { submit() }),
                modifier = Modifier.fillMaxWidth(),
            )
            if (creating) {
                Spacer(Modifier.height(12.dp))
                Text(
                    "This server has no account yet. Confirm the password to create it (at least 10 characters).",
                    color = c.accent, fontSize = 14.sp,
                )
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    value = confirm,
                    onValueChange = { confirm = it },
                    label = { Text("Confirm password") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { submit() }),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            error?.let {
                Spacer(Modifier.height(12.dp))
                Text(it, color = c.neg, fontSize = 14.sp)
            }
            Spacer(Modifier.height(20.dp))
            Button(onClick = { submit() }, enabled = isReady() && !busy, modifier = Modifier.fillMaxWidth().height(48.dp)) {
                if (busy) {
                    CircularProgressIndicator(strokeWidth = 2.dp, modifier = Modifier.height(20.dp))
                } else {
                    Text(if (creating) "Create account" else "Sign in", fontSize = 16.sp)
                }
            }

            Spacer(Modifier.height(28.dp))
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .background(c.track)
                    .padding(16.dp),
            ) {
                Text("Reaching your server", fontWeight = FontWeight.Bold, color = c.text, fontSize = 15.sp)
                Spacer(Modifier.height(6.dp))
                Text(
                    "1. Install Tailscale on the server and on this phone, signed in to the same account.\n" +
                        "2. On the server, share the app over HTTPS:",
                    color = c.muted, fontSize = 14.sp,
                )
                Text(
                    "sudo tailscale serve --bg --https=443 http://127.0.0.1:8090",
                    fontFamily = FontFamily.Monospace, fontSize = 12.sp, color = c.text,
                    modifier = Modifier.padding(vertical = 6.dp),
                )
                Text(
                    "3. Use the server's Tailscale name as the address, like https://my-pi.my-tailnet.ts.net. The Tailscale app shows it.",
                    color = c.muted, fontSize = 14.sp,
                )
            }
            Spacer(Modifier.height(32.dp))
        }
    }
}
