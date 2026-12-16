package tech.chaitalks.arthasastra.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.width
import androidx.compose.material3.OutlinedButton
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.data.Category
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.Breakdown
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Owed
import tech.chaitalks.arthasastra.data.TxnDetail

@Composable
fun TransactionScreen(id: Long) {
    val nav = LocalNav.current
    val loader = rememberLoader(id) { api -> api.transaction(id) to api.categories() }
    Column(Modifier.fillMaxSize()) {
        BackHeader("Transaction", onBack = { nav.back() })
        LoaderBox(loader) { (t, cats) -> TransactionEditor(t, cats, onSaved = { loader.refresh() }) }
    }
}

@Composable
private fun TransactionEditor(t: TxnDetail, categories: List<Category>, onSaved: () -> Unit) {
    val model = LocalModel.current
    val nav = LocalNav.current
    val snackbar = LocalSnackbar.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()

    var categoryId by remember(t) { mutableStateOf(t.categoryId) }
    var note by remember(t) { mutableStateOf(t.note ?: "") }
    var hidden by remember(t) { mutableStateOf(t.hidden) }
    var makeRule by remember(t) { mutableStateOf(false) }
    var picking by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    val chosen = categories.firstOrNull { it.id == categoryId }
    val dirty = categoryId != t.categoryId || note != (t.note ?: "") || hidden != t.hidden || makeRule

    Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(16.dp)) {
        Amount(t.amount, size = 34)
        Text(t.name, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = c.text)
        Spacer(Modifier.height(4.dp))
        Text(
            listOfNotNull(Dates.dayLabel(t.date), t.account, if (t.pending) "Pending" else null).joinToString(" · "),
            color = c.muted, fontSize = 15.sp,
            modifier = Modifier.clickable { nav.open(Screen.AccountDetail(t.accountId)) },
        )
        t.merchant?.takeIf { it != t.name }?.let { Text("Merchant: $it", color = c.muted, fontSize = 14.sp) }
        t.plaidCategory?.let { Text("Bank's category: $it", color = c.muted, fontSize = 14.sp) }

        if (t.amount > 0) {
            Spacer(Modifier.height(16.dp))
            SplitCard(t) { nav.open(Screen.Split(t.id)) }
        }

        Spacer(Modifier.height(24.dp))
        Text("Category", color = c.muted, fontSize = 13.sp)
        Row(
            Modifier.fillMaxWidth().clickable { picking = true }.padding(vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Dot(hexColor(chosen?.color ?: t.color), 12.dp)
            Text(chosen?.name ?: t.category, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = c.text, modifier = Modifier.weight(1f).padding(start = 10.dp))
            Text("Change", color = c.accent)
        }
        HorizontalDivider(color = c.line)
        Row(Modifier.fillMaxWidth().clickable { makeRule = !makeRule }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Checkbox(checked = makeRule, onCheckedChange = { makeRule = it })
            Text(
                "Always use this category for ${t.ruleLabel}" + if (t.hasRule) " (replaces the current rule)" else "",
                color = c.text, fontSize = 15.sp,
            )
        }

        Spacer(Modifier.height(12.dp))
        OutlinedTextField(
            value = note,
            onValueChange = { if (it.length <= 200) note = it },
            label = { Text("Note") },
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(12.dp))
        Row(Modifier.fillMaxWidth().clickable { hidden = !hidden }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Hide from totals", color = c.text, fontSize = 15.sp)
                Text("For duplicates and things that aren't really spending.", color = c.muted, fontSize = 13.sp)
            }
            Switch(checked = hidden, onCheckedChange = { hidden = it })
        }

        Spacer(Modifier.height(24.dp))
        Button(
            onClick = {
                saving = true
                scope.launch {
                    try {
                        val others = model.api.saveTransaction(t.id, categoryId, note, hidden, makeRule)
                        model.changed()
                        snackbar.showSnackbar(
                            if (others > 0) "Saved. Rule added; $others other ${if (others == 1) "transaction" else "transactions"} updated."
                            else "Saved.",
                        )
                        onSaved()
                    } catch (e: Exception) {
                        snackbar.showSnackbar(model.messageFor(e))
                    } finally {
                        saving = false
                    }
                }
            },
            enabled = dirty && !saving,
            modifier = Modifier.fillMaxWidth().height(48.dp),
        ) { Text(if (saving) "Saving…" else "Save") }
    }

    if (picking) {
        AlertDialog(
            onDismissRequest = { picking = false },
            confirmButton = { TextButton(onClick = { picking = false }) { Text("Cancel") } },
            title = { Text("Category") },
            text = {
                LazyColumn(Modifier.heightIn(max = 420.dp)) {
                    items(categories, key = { it.id }) { cat ->
                        Row(
                            Modifier.fillMaxWidth().clickable { categoryId = cat.id; picking = false }.padding(vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Dot(hexColor(cat.color), 12.dp)
                            Text(
                                cat.name, fontSize = 16.sp, modifier = Modifier.weight(1f).padding(start = 12.dp),
                                fontWeight = if (cat.id == categoryId) FontWeight.Bold else FontWeight.Normal,
                            )
                            if (cat.kind != "expense") Text(cat.kind, fontSize = 12.sp, color = c.muted)
                        }
                    }
                }
            },
        )
    }
}

/** Paid for everyone? Split the bill so only your share counts. */
@Composable
private fun SplitCard(t: TxnDetail, onOpen: () -> Unit) {
    val c = LocalArtha.current
    val shape = RoundedCornerShape(12.dp)
    val s = t.split
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .border(1.dp, c.fieldLine, shape)
            .then(if (s?.saved == true) Modifier else Modifier.clickable(onClick = onOpen))
            .padding(14.dp),
    ) {
        when {
            s != null && s.saved -> {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Your share ${Money.fmt(s.myShare ?: 0L)}", fontSize = 17.sp, fontWeight = FontWeight.Bold, color = c.text, modifier = Modifier.weight(1f))
                    TextButton(onClick = onOpen) { Text("Edit") }
                }
                Text("of ${Money.fmt(s.total ?: 0L)}. Only your share counts toward budgets.", color = c.muted, fontSize = 14.sp)
                if (s.total != null && s.total != t.amount) {
                    Text(
                        "Your card was charged ${Money.fmt(t.amount)} but the split covers ${Money.fmt(s.total)}. Update the split to match.",
                        color = c.warn, fontSize = 14.sp, modifier = Modifier.padding(top = 4.dp),
                    )
                }
                s.breakdown?.let { ForSplitwise(t.id, s.total ?: 0L, it) }
            }
            s != null -> {
                Text("Split not saved yet", fontSize = 17.sp, fontWeight = FontWeight.Bold, color = c.text)
                Text("The full charge still counts. Tap to carry on.", color = c.muted, fontSize = 14.sp)
            }
            else -> {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("Paid for others?", fontSize = 17.sp, fontWeight = FontWeight.Bold, color = c.text, modifier = Modifier.weight(1f))
                    Text("Split bill", color = c.accent, fontWeight = FontWeight.Bold)
                }
                Text("Upload the bill and pick who had what. Only your share counts, and you get everyone's amount to copy into Splitwise.", color = c.muted, fontSize = 14.sp)
            }
        }
    }
}

private const val SPLITWISE_PACKAGE = "com.Splitwise.SplitwiseMobile"

/**
 * Everyone's amount with a Copy button each, ready for a Splitwise expense
 * split "by exact amounts". Copying someone's amount ticks them off.
 */
@Composable
private fun ForSplitwise(txnId: Long, total: Long, initial: Breakdown) {
    val c = LocalArtha.current
    val model = LocalModel.current
    val snackbar = LocalSnackbar.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var b by remember(initial) { mutableStateOf(initial) }

    fun copy(label: String, text: String) {
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        cm.setPrimaryClip(ClipData.newPlainText(label, text))
        // Android 13+ shows its own "Copied" confirmation.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) scope.launch { snackbar.showSnackbar("Copied $text") }
    }

    fun tick(o: Owed, done: Boolean) {
        b = b.copy(people = b.people.map { if (it.id == o.id) it.copy(done = done) else it })
        scope.launch {
            try {
                b = model.api.splitDone(txnId, o.id, done)
            } catch (e: Exception) {
                snackbar.showSnackbar(model.messageFor(e))
            }
        }
    }

    Spacer(Modifier.height(12.dp))
    Text("For Splitwise", fontSize = 15.sp, fontWeight = FontWeight.ExtraBold, color = c.text)
    Text("Add an expense of ${Money.fmt(total)} split by exact amounts, and copy each amount in.", color = c.muted, fontSize = 13.sp)
    b.people.forEach { o ->
        Row(Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
            if (o.me) Spacer(Modifier.width(48.dp)) else Checkbox(checked = o.done, onCheckedChange = { tick(o, it) })
            Text(
                if (o.me) "You" else o.name, fontSize = 15.sp, fontWeight = FontWeight.SemiBold,
                color = if (o.done) c.muted else c.text,
                textDecoration = if (o.done) TextDecoration.LineThrough else null,
                modifier = Modifier.weight(1f),
            )
            Text(Money.fmt(o.cents), fontSize = 15.sp, fontWeight = FontWeight.Bold, color = if (o.done) c.muted else c.text)
            TextButton(onClick = {
                copy(o.name, o.amount)
                if (!o.me && !o.done) tick(o, true)
            }) { Text("Copy") }
        }
    }
    Row(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = {
            val launch = context.packageManager.getLaunchIntentForPackage(SPLITWISE_PACKAGE)
                ?: Intent(Intent.ACTION_VIEW, Uri.parse("https://secure.splitwise.com/#/all"))
            runCatching { context.startActivity(launch) }
        }) { Text("Open Splitwise") }
        OutlinedButton(onClick = {
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, b.shareText)
            runCatching { context.startActivity(Intent.createChooser(send, "Share the split")) }
        }) { Text("Share") }
        TextButton(onClick = { copy("Split", b.shareText) }) { Text("Copy all") }
    }
}
