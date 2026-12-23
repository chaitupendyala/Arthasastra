package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.data.Account
import tech.chaitalks.arthasastra.data.AccountDetail
import tech.chaitalks.arthasastra.data.AccountsData
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.TxnFilter

private val GROUP_TITLES = listOf("Cash", "Investments", "Property and other", "Credit cards", "Loans", "Hidden")

private fun groupOf(a: Account): Int = when {
    a.hidden -> 5
    a.type == "depository" -> 0
    a.type == "investment" -> 1
    a.type == "credit" -> 3
    a.type == "loan" -> 4
    else -> 2
}

@Composable
fun AccountsScreen() {
    val loader = rememberLoader(Unit) { it.accounts() }
    var adding by remember { mutableStateOf(false) }
    val c = LocalArtha.current
    Column(Modifier.fillMaxSize()) {
        Header("Accounts") {
            TextButton(onClick = { adding = true }) { Text("Add", color = c.accent, fontWeight = FontWeight.Bold) }
        }
        LoaderBox(loader) { data -> AccountsList(data) }
    }
    if (adding) AddAccountDialog(onDone = { adding = false; loader.refresh() })
}

@Composable
private fun AccountsList(data: AccountsData) {
    val nav = LocalNav.current
    val c = LocalArtha.current
    val groups = data.accounts.groupBy(::groupOf).toSortedMap()
    LazyColumn(Modifier.fillMaxSize()) {
        item {
            Column(Modifier.fillMaxWidth().togglesAmounts().padding(16.dp)) {
                Text("Net worth", color = c.muted, fontSize = 14.sp)
                Text(
                    masked(Money.fmt(data.netWorth.total)), fontSize = 32.sp, fontWeight = FontWeight.ExtraBold,
                    color = signColor(data.netWorth.total),
                )
                Text("${masked(Money.fmt(data.netWorth.assets))} assets · ${masked(Money.fmt(data.netWorth.liabilities))} owed", color = c.muted, fontSize = 14.sp)
            }
        }
        if (data.accounts.isEmpty()) item { EmptyView("No accounts yet. Link a bank on the website, or add a manual account.") }
        groups.forEach { (g, list) ->
            item(key = "g$g") {
                val total = list.sumOf { it.balance ?: 0L }
                SectionTitle(GROUP_TITLES[g], if (g == 5) null else masked(Money.fmt(total)))
            }
            items(list, key = { "a${it.id}" }) { a ->
                ListRow(onClick = { nav.open(Screen.AccountDetail(a.id)) }) {
                    TwoLines(a.label, "${a.institution} · ${a.typeLabel}", dim = a.hidden)
                    Column(horizontalAlignment = Alignment.End) {
                        Text(
                            masked(a.balance?.let { Money.fmt(it) } ?: "—"), fontWeight = FontWeight.Bold,
                            color = if (a.liability) c.neg else c.text,
                        )
                        if (a.needsRelogin) Tag("Needs sign-in", c.warn)
                    }
                }
            }
        }
    }
}

private val MANUAL_TYPES = listOf(
    "depository" to "Cash", "investment" to "Investment", "property" to "Property",
    "credit" to "Credit card", "loan" to "Loan",
)

@Composable
private fun AddAccountDialog(onDone: () -> Unit) {
    val model = LocalModel.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf("") }
    var type by remember { mutableStateOf("property") }
    var balance by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Manual account") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text("For things Plaid can't see, like a house, a car or cash.", color = c.muted, fontSize = 14.sp)
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(8.dp))
                MANUAL_TYPES.forEach { (value, label) ->
                    Row(Modifier.fillMaxWidth().clickable { type = value }, verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(selected = type == value, onClick = { type = value })
                        Text(label)
                    }
                }
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    balance, { balance = it }, label = { Text("Balance") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal), modifier = Modifier.fillMaxWidth(),
                )
                error?.let { Text(it, color = c.neg, fontSize = 14.sp, modifier = Modifier.padding(top = 8.dp)) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && name.isNotBlank() && balance.isNotBlank(),
                onClick = {
                    busy = true
                    scope.launch {
                        try {
                            model.api.createAccount(name, type, balance)
                            model.changed()
                            onDone()
                        } catch (e: Exception) {
                            error = model.messageFor(e)
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text("Add") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}

@Composable
fun AccountScreen(id: Long) {
    val nav = LocalNav.current
    val loader = rememberLoader(id) { it.account(id) }
    Column(Modifier.fillMaxSize()) {
        BackHeader(loader.data?.account?.label ?: "Account", onBack = { nav.back() })
        LoaderBox(loader) { d -> AccountBody(d, onChanged = { loader.refresh() }) }
    }
}

@Composable
private fun AccountBody(d: AccountDetail, onChanged: () -> Unit) {
    val model = LocalModel.current
    val nav = LocalNav.current
    val snackbar = LocalSnackbar.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()
    val a = d.account

    var name by remember(d) { mutableStateOf(a.name) }
    var balance by remember(d) { mutableStateOf(a.balance?.let { Money.plain(it) } ?: "") }
    var hidden by remember(d) { mutableStateOf(a.hidden) }
    var confirmDelete by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val dirty = hidden != a.hidden || (a.isManual && (name != a.name || balance != (a.balance?.let { Money.plain(it) } ?: "")))

    fun save() {
        busy = true
        scope.launch {
            try {
                model.api.saveAccount(a.id, if (a.isManual) name else null, if (a.isManual) balance else null, hidden)
                model.changed()
                snackbar.showSnackbar("Saved.")
                onChanged()
            } catch (e: Exception) {
                snackbar.showSnackbar(model.messageFor(e))
            } finally {
                busy = false
            }
        }
    }

    LazyColumn(Modifier.fillMaxSize().imePadding()) {
        item {
            Column(Modifier.fillMaxWidth().padding(16.dp)) {
                Text("${a.institution} · ${a.typeLabel}", color = c.muted, fontSize = 14.sp)
                Text(
                    masked(a.balance?.let { Money.fmt(it) } ?: "—"), fontSize = 32.sp, fontWeight = FontWeight.ExtraBold,
                    color = if (a.liability) c.neg else c.text,
                )
                a.balanceUpdatedAt?.let { Text("Updated ${Dates.ago(it)}", color = c.muted, fontSize = 13.sp) }
                if (a.needsRelogin) Banner("This bank needs you to sign in again. Fix it under Connections on the website.")
                Spacer(Modifier.height(12.dp))
                Row {
                    Column(Modifier.weight(1f)) {
                        Text("In this month", color = c.muted, fontSize = 13.sp)
                        Text(masked(Money.fmt(d.monthIn)), color = c.pos, fontWeight = FontWeight.Bold, fontSize = 17.sp)
                    }
                    Column(Modifier.weight(1f)) {
                        Text("Out this month", color = c.muted, fontSize = 13.sp)
                        Text(masked(Money.fmt(d.monthOut)), color = c.text, fontWeight = FontWeight.Bold, fontSize = 17.sp)
                    }
                }
            }
        }

        item {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
                if (a.isManual) {
                    OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                    Spacer(Modifier.height(8.dp))
                    OutlinedTextField(
                        balance, { balance = it }, label = { Text("Balance") }, singleLine = true,
                        visualTransformation = if (model.amountsHidden) PasswordVisualTransformation() else VisualTransformation.None,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal), modifier = Modifier.fillMaxWidth(),
                    )
                }
                Row(Modifier.fillMaxWidth().clickable { hidden = !hidden }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Hide this account", color = c.text, fontSize = 15.sp)
                        Text("Leaves it out of net worth and totals.", color = c.muted, fontSize = 13.sp)
                    }
                    Switch(checked = hidden, onCheckedChange = { hidden = it })
                }
                Button(onClick = { save() }, enabled = dirty && !busy, modifier = Modifier.fillMaxWidth()) { Text("Save") }
                if (a.isManual) {
                    Spacer(Modifier.height(8.dp))
                    OutlinedButton(onClick = { confirmDelete = true }, modifier = Modifier.fillMaxWidth()) { Text("Delete account", color = c.neg) }
                }
            }
        }

        item { SectionTitle("Recent", null) }
        if (d.recent.isEmpty()) item { EmptyView("No transactions.") }
        items(d.recent, key = { "r${it.id}" }) { t ->
            ListRow(onClick = { nav.open(Screen.Txn(t.id)) }) {
                Dot(hexColor(t.color))
                TwoLines(t.name, "${Dates.dayLabel(t.date)} · ${t.category}")
                Column(horizontalAlignment = Alignment.End) {
                    Amount(t.amount)
                    if (t.pending) Tag("Pending")
                }
            }
        }
        item {
            TextButton(
                onClick = { nav.open(Screen.Activity(TxnFilter(accountId = a.id, accountLabel = a.label))) },
                modifier = Modifier.padding(8.dp),
            ) { Text("All transactions") }
        }
    }

    if (confirmDelete) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text("Delete ${a.name}?") },
            text = { Text("This removes the manual account and can't be undone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    scope.launch {
                        try {
                            model.api.deleteAccount(a.id)
                            model.changed()
                            nav.back()
                        } catch (e: Exception) {
                            snackbar.showSnackbar(model.messageFor(e))
                        }
                    }
                }) { Text("Delete", color = c.neg) }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }
}
