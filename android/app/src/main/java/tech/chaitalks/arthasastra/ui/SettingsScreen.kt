package tech.chaitalks.arthasastra.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.BuildConfig
import tech.chaitalks.arthasastra.data.Rule

@Composable
fun SettingsScreen() {
    val model = LocalModel.current
    val nav = LocalNav.current
    val snackbar = LocalSnackbar.current
    val context = LocalContext.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()
    val rules = rememberLoader(Unit) { it.rules() }
    var syncing by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<Rule?>(null) }
    var confirmSignOut by remember { mutableStateOf(false) }
    var username by remember { mutableStateOf(model.session.username.ifBlank { "…" }) }
    LaunchedEffect(Unit) {
        runCatching { model.api.me() }.onSuccess {
            username = it
            model.session.username = it
        }
    }

    fun openUrl(url: String) {
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
    }

    Column(Modifier.fillMaxSize()) {
        Header("Settings")
        LazyColumn(Modifier.fillMaxSize()) {
            item {
                Column(Modifier.fillMaxWidth().padding(16.dp)) {
                    Text("Signed in as", color = c.muted, fontSize = 13.sp)
                    Text(username, color = c.text, fontSize = 17.sp, fontWeight = FontWeight.Bold)
                    Text(model.session.server, color = c.muted, fontSize = 14.sp)
                    Spacer(Modifier.height(12.dp))
                    Button(
                        onClick = {
                            syncing = true
                            scope.launch {
                                try {
                                    val r = model.api.syncNow()
                                    model.changed()
                                    snackbar.showSnackbar(r.message)
                                } catch (e: Exception) {
                                    snackbar.showSnackbar(model.messageFor(e))
                                } finally {
                                    syncing = false
                                }
                            }
                        },
                        enabled = !syncing,
                        modifier = Modifier.fillMaxWidth(),
                    ) { Text(if (syncing) "Syncing… this can take a minute" else "Sync now") }
                    Spacer(Modifier.height(8.dp))
                    OutlinedButton(onClick = { openUrl(model.session.server + "/connections") }, modifier = Modifier.fillMaxWidth()) {
                        Text("Link or fix banks (website)")
                    }
                }
            }

            item {
                ListRow(onClick = { nav.open(Screen.Budgets) }) {
                    TwoLines("Budgets", "Monthly limits per category")
                    Text("›", color = c.muted, fontSize = 22.sp)
                }
            }

            item {
                ListRow(onClick = { nav.open(Screen.Trends) }) {
                    TwoLines("Trends", "Spending pace, months, categories and net worth")
                    Text("›", color = c.muted, fontSize = 22.sp)
                }
            }

            item { SectionTitle("Category rules", null) }
            val list: List<Rule>? = rules.data
            if (list == null) {
                item { EmptyView(rules.error ?: "Loading…") }
            } else if (list.isEmpty()) {
                item { EmptyView("No rules yet. Tick \"Always use this category\" when you recategorise a transaction.") }
            } else {
                items(list, key = { it.id }) { r ->
                    ListRow {
                        Dot(hexColor(r.color))
                        TwoLines(r.merchant, r.category)
                        TextButton(onClick = { deleting = r }) { Text("Delete", color = c.neg) }
                    }
                }
            }

            item { SectionTitle("Widgets", null) }
            item {
                Text(
                    "Long-press your home screen, tap Widgets, and find Arthaśāstṛ. There's a snapshot (net worth and this month), budgets, recent transactions, and one for each chart in Trends. They refresh about every 30 minutes and whenever you open the app.",
                    color = c.muted, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 16.dp),
                )
            }

            item { SectionTitle("Notifications", null) }
            item {
                Column(Modifier.padding(horizontal = 16.dp)) {
                    Text(
                        "Notifications come through the ntfy app. To make tapping one open this app instead of the browser, set ARTHA_NOTIFY_OPENS=app in the server's .env.",
                        color = c.muted, fontSize = 14.sp,
                    )
                }
            }

            item {
                Column(Modifier.fillMaxWidth().padding(16.dp)) {
                    OutlinedButton(onClick = { confirmSignOut = true }, modifier = Modifier.fillMaxWidth()) { Text("Sign out or change server", color = c.neg) }
                    Spacer(Modifier.height(12.dp))
                    Text("Version ${BuildConfig.VERSION_NAME}", color = c.muted, fontSize = 13.sp)
                }
            }
        }
    }

    deleting?.let { r ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete rule?") },
            text = { Text("${r.merchant} transactions will go back to the bank's category.") },
            confirmButton = {
                TextButton(onClick = {
                    deleting = null
                    scope.launch {
                        try {
                            model.api.deleteRule(r.id)
                            model.changed()
                            rules.refresh()
                        } catch (e: Exception) {
                            snackbar.showSnackbar(model.messageFor(e))
                        }
                    }
                }) { Text("Delete", color = c.neg) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }

    if (confirmSignOut) {
        AlertDialog(
            onDismissRequest = { confirmSignOut = false },
            title = { Text("Sign out?") },
            text = { Text("You'll go back to the setup screen, where you can sign in again or connect to another server. Widgets stop updating until you do.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmSignOut = false
                    scope.launch {
                        model.api.logout()
                        model.signOut()
                    }
                }) { Text("Sign out", color = c.neg) }
            },
            dismissButton = { TextButton(onClick = { confirmSignOut = false }) { Text("Cancel") } },
        )
    }
}
