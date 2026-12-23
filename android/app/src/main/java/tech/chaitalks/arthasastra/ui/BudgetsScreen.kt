package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import tech.chaitalks.arthasastra.data.BudgetLine
import tech.chaitalks.arthasastra.data.Budgets
import tech.chaitalks.arthasastra.data.Money

/** Green when on track, amber when spending runs ahead of the month, red when over. */
@Composable
fun statusColor(status: String): Color {
    val c = LocalArtha.current
    return when (status) {
        "ok" -> c.pos
        "ahead" -> c.warn
        "over" -> c.neg
        else -> c.muted
    }
}

/** A budget bar with a tick where spending would be at an even pace. */
@Composable
fun BudgetBar(pct: Int, pacePct: Int?, status: String, height: Dp = 6.dp) {
    val c = LocalArtha.current
    BoxWithConstraints(Modifier.fillMaxWidth().height(height + 6.dp), contentAlignment = Alignment.CenterStart) {
        Box(Modifier.fillMaxWidth().height(height).clip(RoundedCornerShape(height / 2)).background(c.track)) {
            Box(Modifier.fillMaxWidth(pct.coerceIn(0, 100) / 100f).fillMaxHeight().clip(RoundedCornerShape(height / 2)).background(statusColor(status)))
        }
        if (pacePct != null) {
            Box(
                Modifier
                    .offset(x = (maxWidth * (pacePct.coerceIn(0, 100) / 100f)) - 1.dp)
                    .width(2.dp)
                    .fillMaxHeight()
                    .clip(RoundedCornerShape(1.dp))
                    .background(c.text.copy(alpha = 0.55f)),
            )
        }
    }
}

fun budgetDetail(b: BudgetLine): String = buildString {
    append("${Money.whole(b.spent)} of ${Money.whole(b.available)}")
    b.perDay?.let { append(" · ${Money.whole(it)}/day") }
    if (b.status == "ahead") append(" · ahead of pace")
    if (b.rollover && b.carry != 0L) append(" · ${if (b.carry > 0) "+" else "−"}${Money.whole(Math.abs(b.carry))} rolled over")
}

/** One budgeted category: name, what's left, bar, and the details under it. */
@Composable
fun BudgetRow(b: BudgetLine, onClick: () -> Unit) {
    val c = LocalArtha.current
    Column(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Dot(hexColor(b.color))
            Text(b.name, fontSize = 15.sp, color = c.text, modifier = Modifier.weight(1f).padding(start = 10.dp))
            Text(
                masked(Money.leftOrOver(b.left)), fontSize = 15.sp, fontWeight = FontWeight.Bold,
                color = when (b.status) { "over" -> c.neg; "ahead" -> c.warn; else -> c.text },
            )
        }
        Spacer(Modifier.height(4.dp))
        BudgetBar(b.usedPct, b.pacePct, b.status)
        Text(masked(budgetDetail(b)), fontSize = 13.sp, color = c.muted)
    }
}

/** The all-budgets line: total left, a bar, and "X of Y spent · N days left". */
@Composable
fun BudgetTotal(b: Budgets) {
    val c = LocalArtha.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp)) {
        Text(
            masked(Money.leftOrOver(b.totalLeft)), fontSize = 23.sp, fontWeight = FontWeight.ExtraBold,
            color = if (b.totalStatus == "over") c.neg else c.text,
        )
        Spacer(Modifier.height(6.dp))
        BudgetBar(b.totalPct, b.totalPacePct, b.totalStatus, height = 8.dp)
        val days = if (b.isCurrentMonth && b.daysLeft > 0) " · ${b.daysLeft} ${if (b.daysLeft == 1) "day" else "days"} left" else ""
        Text("${masked("${Money.whole(b.totalSpent)} of ${Money.whole(b.totalAvailable)}")} spent$days", fontSize = 13.sp, color = c.muted)
    }
}

/** Every spending category: set, change or remove its monthly limit. */
@Composable
fun BudgetsScreen() {
    val nav = LocalNav.current
    val loader = rememberLoader(Unit) { it.budgets() }
    var editing by remember { mutableStateOf<BudgetLine?>(null) }
    Column(Modifier.fillMaxSize()) {
        BackHeader("Budgets", onBack = { nav.back() })
        LoaderBox(loader) { b -> BudgetsBody(b, onEdit = { editing = it }) }
    }
    editing?.let { line ->
        BudgetDialog(line, onDone = { saved ->
            editing = null
            if (saved) loader.refresh()
        })
    }
}

@Composable
private fun BudgetsBody(b: Budgets, onEdit: (BudgetLine) -> Unit) {
    val c = LocalArtha.current
    val budgeted = b.items.filter { it.budgeted }
    val others = b.items.filter { !it.budgeted }
    LazyColumn(Modifier.fillMaxSize()) {
        item {
            Text(
                "Limits repeat every month. A change applies from this month on, so past months keep theirs. Tap a category to set its limit.",
                color = c.muted, fontSize = 14.sp, modifier = Modifier.padding(16.dp),
            )
        }
        if (budgeted.isNotEmpty()) {
            item { BudgetTotal(b) }
            item { SectionTitle("With a limit", "${masked(Money.whole(budgeted.sumOf { it.limit ?: 0L }))}/mo") }
            items(budgeted, key = { "b${it.categoryId}" }) { line ->
                BudgetRow(line) { onEdit(line) }
                HorizontalDivider(color = c.line)
            }
        }
        item { SectionTitle(if (budgeted.isEmpty()) "Categories" else "No limit", null) }
        items(others, key = { "o${it.categoryId}" }) { line ->
            val avg = if (line.average > 0) " · avg ${Money.whole(line.average)}/mo" else ""
            ListRow(onClick = { onEdit(line) }) {
                Dot(hexColor(line.color))
                TwoLines(line.name, masked("${Money.whole(line.spent.coerceAtLeast(0))} this month$avg"))
                Tag("Set limit", c.accent)
            }
        }
    }
}

@Composable
private fun BudgetDialog(line: BudgetLine, onDone: (saved: Boolean) -> Unit) {
    val model = LocalModel.current
    val c = LocalArtha.current
    val scope = rememberCoroutineScope()
    var limit by remember { mutableStateOf(line.limit?.let(Money::limit) ?: "") }
    var rollover by remember { mutableStateOf(line.rollover) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }

    fun save(value: String?) {
        busy = true
        scope.launch {
            try {
                model.api.saveBudget(line.categoryId, value, rollover && !value.isNullOrBlank())
                model.changed()
                onDone(true)
            } catch (e: Exception) {
                error = model.messageFor(e)
            } finally {
                busy = false
            }
        }
    }

    AlertDialog(
        onDismissRequest = { onDone(false) },
        title = { Text(line.name) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(
                    "${Money.whole(line.spent.coerceAtLeast(0))} spent this month" +
                        if (line.average > 0) " · ${Money.whole(line.average)} a month on average" else "",
                    color = c.muted, fontSize = 14.sp,
                )
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(
                    limit, { limit = it }, label = { Text("Monthly limit") }, prefix = { Text("$") }, singleLine = true,
                    placeholder = { Text("No limit") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal), modifier = Modifier.fillMaxWidth(),
                )
                if (line.average > 0) {
                    TextButton(onClick = { limit = Money.limit(line.average) }) { Text("Use the 3-month average (${Money.whole(line.average)})") }
                }
                Row(Modifier.fillMaxWidth().clickable { rollover = !rollover }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("Roll over", color = c.text, fontSize = 15.sp)
                        Text("What's left carries into next month; overspending comes out of it.", color = c.muted, fontSize = 13.sp)
                    }
                    Switch(checked = rollover, onCheckedChange = { rollover = it })
                }
                if (line.budgeted) {
                    Spacer(Modifier.height(4.dp))
                    OutlinedButton(onClick = { save(null) }, enabled = !busy, modifier = Modifier.fillMaxWidth()) {
                        Text("Remove limit", color = c.neg)
                    }
                }
                error?.let { Text(it, color = c.neg, fontSize = 14.sp, modifier = Modifier.padding(top = 8.dp)) }
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && limit.isNotBlank(), onClick = { save(limit) }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = { onDone(false) }) { Text("Cancel") } },
    )
}
