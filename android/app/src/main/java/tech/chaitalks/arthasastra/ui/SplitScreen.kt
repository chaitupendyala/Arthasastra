package tech.chaitalks.arthasastra.ui

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.provider.ContactsContract
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import tech.chaitalks.arthasastra.data.Computed
import tech.chaitalks.arthasastra.data.Dates
import tech.chaitalks.arthasastra.data.KnownPerson
import tech.chaitalks.arthasastra.data.LineKind
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.Sheet
import tech.chaitalks.arthasastra.data.SplitData
import tech.chaitalks.arthasastra.data.SplitLine
import tech.chaitalks.arthasastra.data.SplitPerson
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale

/** Upload a bill, pick who had what, and save: only your share counts, and you get everyone's amount to copy into Splitwise. */
@Composable
fun SplitScreen(id: Long) {
    val nav = LocalNav.current
    val loader = rememberLoader(id) { api -> api.split(id) }
    Column(Modifier.fillMaxSize()) {
        BackHeader("Split bill", onBack = { nav.back() })
        LoaderBox(loader) { data -> SplitEditor(data) }
    }
}

private val NAME_W = 150.dp
private val CELL_W = 78.dp

private fun weightLabel(w: Double): String {
    if (w <= 0.0) return ""
    val s = if (w == Math.floor(w)) w.toLong().toString() else String.format(Locale.US, "%.2f", w).trimEnd('0').trimEnd('.')
    return "$s×"
}

/** "12.5", "$1,204.50" -> cents, or null. */
private fun parseMoney(s: String): Long? {
    val t = s.replace(",", "").replace("$", "").trim()
    if (t.isEmpty()) return 0L
    if (!Regex("""-?(\d+(\.\d{0,2})?|\.\d{1,2})""").matches(t)) return null
    val neg = t.startsWith("-")
    val parts = t.removePrefix("-").split(".")
    val whole = parts[0].ifEmpty { "0" }.toLong()
    val frac = (parts.getOrElse(1) { "" } + "00").take(2).toLong()
    val cents = whole * 100 + frac
    return if (neg) -cents else cents
}

/**
 * Phones take 12-megapixel photos: a 2400px JPEG reads just as well and
 * uploads in a second. Also applies the photo's rotation. PDFs go as they are.
 */
private suspend fun prepareBill(context: Context, uri: Uri, type: String?): Pair<ByteArray, String> = withContext(Dispatchers.IO) {
    val cr = context.contentResolver
    val mime = type ?: cr.getType(uri) ?: "image/jpeg"
    if (mime == "application/pdf") {
        val bytes = cr.openInputStream(uri)?.use { it.readBytes() } ?: error("Couldn't open that file.")
        return@withContext bytes to mime
    }
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    cr.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
    if (bounds.outWidth <= 0) error("That doesn't look like a photo or a PDF.")
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= 2400) sample *= 2
    val decoded = cr.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sample }) }
        ?: error("Couldn't read that photo.")
    val rotation = runCatching {
        cr.openInputStream(uri)?.use {
            when (ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
                ExifInterface.ORIENTATION_ROTATE_90 -> 90f
                ExifInterface.ORIENTATION_ROTATE_180 -> 180f
                ExifInterface.ORIENTATION_ROTATE_270 -> 270f
                else -> 0f
            }
        } ?: 0f
    }.getOrDefault(0f)
    val scale = minOf(1f, 2400f / maxOf(decoded.width, decoded.height))
    val m = Matrix().apply {
        postScale(scale, scale)
        postRotate(rotation)
    }
    val bmp = Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, m, true)
    val out = ByteArrayOutputStream()
    bmp.compress(Bitmap.CompressFormat.JPEG, 88, out)
    if (bmp !== decoded) bmp.recycle()
    decoded.recycle()
    out.toByteArray() to "image/jpeg"
}

private fun canReadContacts(context: Context) =
    ContextCompat.checkSelfPermission(context, Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED

/** Names in your phone's contacts matching [q]. They stay on the phone; only names you add are sent. */
private suspend fun searchContacts(context: Context, q: String, limit: Int = 6): List<String> = withContext(Dispatchers.IO) {
    if (q.isBlank() || !canReadContacts(context)) return@withContext emptyList()
    val uri = Uri.withAppendedPath(ContactsContract.Contacts.CONTENT_FILTER_URI, Uri.encode(q.trim()))
    val names = linkedSetOf<String>()
    runCatching {
        context.contentResolver.query(
            uri, arrayOf(ContactsContract.Contacts.DISPLAY_NAME_PRIMARY), null, null,
            "${ContactsContract.Contacts.STARRED} DESC, ${ContactsContract.Contacts.DISPLAY_NAME_PRIMARY} ASC",
        )?.use { c ->
            while (c.moveToNext() && names.size < limit) {
                c.getString(0)?.trim()?.takeIf { it.isNotEmpty() && !it.contains('@') && !it.any(Char::isDigit) }?.let { names.add(it) }
            }
        }
    }
    names.toList()
}

private fun cameraUri(context: Context): Uri {
    val dir = File(context.cacheDir, "bills").apply { mkdirs() }
    val file = File(dir, "bill.jpg")
    return FileProvider.getUriForFile(context, "${context.packageName}.files", file)
}

@Composable
private fun SplitEditor(initial: SplitData) {
    val model = LocalModel.current
    val nav = LocalNav.current
    val snackbar = LocalSnackbar.current
    val c = LocalArtha.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val id = initial.txnId

    var data by remember(initial) { mutableStateOf(initial) }
    var sheet by remember(initial) { mutableStateOf(initial.sheet) }
    var computed by remember(initial) { mutableStateOf(initial.computed) }
    var notes by remember(initial) { mutableStateOf(initial.notes) }
    var version by remember(initial) { mutableIntStateOf(0) }
    var busy by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<String?>(null) }
    var statusBad by remember { mutableStateOf(false) }

    var editing by remember { mutableStateOf<Int?>(null) }
    var weighing by remember { mutableStateOf<Pair<Int, SplitPerson>?>(null) }
    var replacing by remember { mutableStateOf<(() -> Unit)?>(null) }
    var removing by remember { mutableStateOf(false) }

    fun edit(s: Sheet) {
        sheet = s
        version++
    }

    // Keep the draft and fetch everyone's new shares, a moment after the last edit.
    LaunchedEffect(version) {
        if (version == 0) return@LaunchedEffect
        delay(350)
        try {
            computed = model.api.splitDraft(id, sheet)
            status = null
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            status = model.messageFor(e)
            statusBad = true
        }
    }

    fun upload(uri: Uri, type: String?) {
        busy = true
        statusBad = false
        status = if (data.parser == "claude") "Reading the bill…" else "Reading the bill on your Pi… this can take half a minute."
        scope.launch {
            try {
                val (bytes, mime) = prepareBill(context, uri, type)
                val d = model.api.uploadReceipt(id, bytes, mime)
                data = d
                sheet = d.sheet
                computed = d.computed
                notes = d.notes
                status = if (d.sheet.lines.isNotEmpty()) "Read ${d.sheet.lines.size} lines. Check them against the bill, then pick who had what." else null
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                status = (e as? IllegalStateException)?.message ?: model.messageFor(e)
                statusBad = true
            } finally {
                busy = false
            }
        }
    }

    val photoUri = remember { cameraUri(context) }
    val takePhoto = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok -> if (ok) upload(photoUri, "image/jpeg") }
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> if (uri != null) upload(uri, null) }
    fun guarded(action: () -> Unit) {
        if (sheet.lines.isEmpty()) action() else replacing = action
    }

    fun setWeight(line: Int, pid: String, w: Double) {
        val l = sheet.lines[line]
        val shares = l.shares.toMutableMap().apply { if (w > 0) put(pid, w) else remove(pid) }
        edit(sheet.copy(lines = sheet.lines.toMutableList().also { it[line] = l.copy(shares = shares) }))
    }

    fun cycle(line: Int, pid: String) {
        val w = sheet.lines[line].shares[pid] ?: 0.0
        setWeight(line, pid, if (w == 0.0) 1.0 else if (w == 1.0) 2.0 else if (w == 2.0) 3.0 else 0.0)
    }

    fun addLine(kind: String) {
        val l = SplitLine(kind, if (kind == LineKind.ITEM) "" else LineKind.label(kind), 0)
        val lines = sheet.lines.toMutableList()
        val at = if (kind == LineKind.ITEM) lines.indexOfLast { it.isItem } + 1 else lines.size
        lines.add(at, l)
        edit(sheet.copy(lines = lines))
        editing = at
    }

    Column(Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState())) {
        // ---- the charge and the bill
        Column(Modifier.padding(16.dp)) {
            Amount(data.amount, size = 34)
            Text(data.title, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = c.text)
            Text(
                listOfNotNull(Dates.dayLabel(data.date), if (data.pending) "Pending" else null).joinToString(" · "),
                color = c.muted, fontSize = 15.sp,
            )
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = { guarded { takePhoto.launch(photoUri) } }, enabled = !busy) {
                    Text(if (data.hasReceipt) "Retake photo" else "Take photo")
                }
                OutlinedButton(onClick = { guarded { pickFile.launch(arrayOf("image/*", "application/pdf")) } }, enabled = !busy) {
                    Text("Choose file")
                }
            }
            if (busy) {
                Spacer(Modifier.height(8.dp))
                CircularProgressIndicator(Modifier.height(24.dp).width(24.dp), strokeWidth = 2.dp)
            }
            val hint = when {
                status != null -> status!!
                !data.hasReceipt && sheet.lines.isEmpty() ->
                    (if (data.parser == "claude") "Claude" else "Your Pi") + " reads the bill into lines you can fix. Or add the items yourself below."
                else -> null
            }
            if (hint != null) {
                Spacer(Modifier.height(8.dp))
                Text(hint, color = if (statusBad) c.neg else c.muted, fontSize = 14.sp)
            }
        }
        HorizontalDivider(color = c.line)
        notes.forEach { Banner(it, c.text) }

        // ---- people
        SectionTitle("Who was there")
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            sheet.people.forEach { p ->
                PersonChip(p) {
                    edit(
                        sheet.copy(
                            people = sheet.people.filter { it.id != p.id },
                            lines = sheet.lines.map { l -> l.copy(shares = l.shares - p.id) },
                        ),
                    )
                }
            }
        }
        AddPeople(sheet.people) { name ->
            val clean = name.trim().replace(Regex("\\s+"), " ")
            val taken = sheet.people.any { it.name.equals(clean, ignoreCase = true) } || clean.equals("you", true) || clean.equals("me", true)
            if (clean.isNotEmpty() && !taken) edit(sheet.copy(people = sheet.people + SplitPerson.named(clean)))
        }

        // ---- the grid: items down the left, people across the top
        SectionTitle("Who had what")
        Text(
            "Tap a box to share an item: once for 1×, again for 2× or 3×, once more to clear. Press and hold for other shares like ½. Tap an item to fix its name or price.",
            color = c.muted, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 16.dp),
        )
        Spacer(Modifier.height(8.dp))
        SplitGrid(
            sheet = sheet,
            computed = computed,
            onCell = { line, p -> cycle(line, p.id) },
            onHold = { line, p -> weighing = line to p },
            onLine = { editing = it },
        )
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedButton(onClick = { addLine(LineKind.ITEM) }) { Text("+ Item") }
            LineKind.extras.forEach { k -> OutlinedButton(onClick = { addLine(k) }) { Text("+ ${LineKind.label(k)}") } }
        }
        if (sheet.people.size > 1 && sheet.lines.any { it.isItem }) {
            TextButton(onClick = {
                val all = sheet.people.associate { it.id to 1.0 }
                edit(sheet.copy(lines = sheet.lines.map { if (it.isItem) it.copy(shares = all) else it }))
            }, modifier = Modifier.padding(horizontal = 8.dp)) { Text("Everyone shares everything") }
        }
        HorizontalDivider(color = c.line)

        // ---- what's left to do, and save
        if (sheet.lines.isNotEmpty() && computed.total != data.amount) {
            val diff = data.amount - computed.total
            Banner("The bill comes to ${Money.fmt(computed.total)} but your card was charged ${Money.fmt(data.amount)}.")
            if (diff > 0 && sheet.lines.none { it.kind == LineKind.TIP }) {
                TextButton(onClick = {
                    edit(sheet.copy(lines = sheet.lines + SplitLine(LineKind.TIP, "Tip", diff)))
                }, modifier = Modifier.padding(horizontal = 8.dp)) { Text("Add the ${Money.fmt(diff)} difference as tip") }
            }
        }
        computed.problems.forEach { Banner(it, c.text) }
        Column(Modifier.padding(16.dp)) {
            if (computed.ready) {
                val others = computed.people.filter { it.id != SplitPerson.ME && it.total != 0L }
                Text(
                    "Your share ${Money.fmt(computed.myShare)}",
                    fontSize = 20.sp, fontWeight = FontWeight.ExtraBold, color = c.text,
                )
                Text(
                    "Counts toward your budget instead of ${Money.fmt(data.amount)}. " +
                        if (others.isEmpty()) "Nobody else has a share yet."
                        else others.joinToString(", ") { "${it.name} owes ${Money.fmt(it.total)}" } + ". After saving you can copy each amount into Splitwise.",
                    color = c.muted, fontSize = 14.sp,
                )
                Spacer(Modifier.height(12.dp))
            }
            Button(
                onClick = {
                    busy = true
                    scope.launch {
                        try {
                            val d = model.api.saveSplit(id, sheet)
                            model.changed()
                            snackbar.showSnackbar("Saved. Your share ${Money.fmt(d.computed.myShare)} counts toward your budget; copy the others' amounts from the transaction.")
                            nav.back()
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            status = model.messageFor(e)
                            statusBad = true
                            snackbar.showSnackbar(status!!)
                        } finally {
                            busy = false
                        }
                    }
                },
                enabled = computed.ready && !busy,
                modifier = Modifier.fillMaxWidth().height(48.dp),
            ) { Text(if (data.saved != null) "Save changes" else "Save split") }
            if (data.saved != null) {
                Spacer(Modifier.height(8.dp))
                OutlinedButton(
                    onClick = { removing = true },
                    enabled = !busy,
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = c.neg),
                    modifier = Modifier.fillMaxWidth().height(48.dp),
                ) { Text("Remove split") }
            }
            Spacer(Modifier.height(24.dp))
        }
    }

    // ---- dialogs
    editing?.let { i ->
        val line = sheet.lines.getOrNull(i)
        if (line == null) {
            editing = null
        } else {
            LineDialog(
                line = line,
                people = sheet.people,
                onSave = { l -> edit(sheet.copy(lines = sheet.lines.toMutableList().also { it[i] = l })); editing = null },
                onDelete = { edit(sheet.copy(lines = sheet.lines.filterIndexed { k, _ -> k != i })); editing = null },
                onDismiss = { editing = null },
            )
        }
    }
    weighing?.let { (line, p) ->
        WeightDialog(
            item = sheet.lines.getOrNull(line)?.name ?: "",
            person = if (p.isMe) "you" else p.name,
            current = sheet.lines.getOrNull(line)?.shares?.get(p.id) ?: 0.0,
            onPick = { w -> setWeight(line, p.id, w); weighing = null },
            onDismiss = { weighing = null },
        )
    }
    replacing?.let { action ->
        AlertDialog(
            onDismissRequest = { replacing = null },
            title = { Text("Replace the lines?") },
            text = { Text("The ${sheet.lines.size} lines you have will be replaced by what the new bill says. The people stay.") },
            confirmButton = { TextButton(onClick = { replacing = null; action() }) { Text("Replace") } },
            dismissButton = { TextButton(onClick = { replacing = null }) { Text("Cancel") } },
        )
    }
    if (removing) {
        AlertDialog(
            onDismissRequest = { removing = false },
            title = { Text("Remove this split?") },
            text = {
                Text(
                    "The full ${Money.fmt(data.amount)} will count toward your budget again. Anything you entered in Splitwise stays there.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    removing = false
                    busy = true
                    scope.launch {
                        try {
                            model.api.deleteSplit(id)
                            model.changed()
                            snackbar.showSnackbar("Split removed.")
                            nav.back()
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            snackbar.showSnackbar(model.messageFor(e))
                        } finally {
                            busy = false
                        }
                    }
                }) { Text("Remove", color = c.neg) }
            },
            dismissButton = { TextButton(onClick = { removing = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun PersonChip(p: SplitPerson, onRemove: () -> Unit) {
    val c = LocalArtha.current
    val shape = RoundedCornerShape(50)
    Row(
        Modifier
            .clip(shape)
            .then(if (p.isMe) Modifier.background(c.text) else Modifier.border(1.dp, c.fieldLine, shape))
            .heightIn(min = 40.dp)
            .padding(start = 14.dp, end = if (p.isMe) 14.dp else 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(if (p.isMe) "You" else p.name, fontWeight = FontWeight.Bold, color = if (p.isMe) c.bg else c.text, fontSize = 15.sp)
        if (!p.isMe) {
            TextButton(onClick = onRemove) { Text("×", color = c.muted, fontSize = 18.sp) }
        }
    }
}

/** Items down the left; one column per person, scrolling sideways together. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SplitGrid(
    sheet: Sheet,
    computed: Computed,
    onCell: (Int, SplitPerson) -> Unit,
    onHold: (Int, SplitPerson) -> Unit,
    onLine: (Int) -> Unit,
) {
    val c = LocalArtha.current
    val h = rememberScrollState()

    @Composable
    fun Left(i: Int?, title: String, sub: String?, warn: Boolean = false, bold: Boolean = false) {
        Column(
            Modifier
                .width(NAME_W)
                .then(if (i != null) Modifier.clickable { onLine(i) } else Modifier)
                .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        ) {
            Text(
                title.ifBlank { "Untitled" }, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis,
                fontWeight = if (bold) FontWeight.ExtraBold else FontWeight.SemiBold,
                color = if (warn) c.warn else if (title.isBlank()) c.muted else c.text,
            )
            if (sub != null) Text(sub, fontSize = 13.sp, color = c.muted)
        }
    }

    Column(Modifier.fillMaxWidth()) {
        // header
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(NAME_W).padding(start = 16.dp)) { Text("Item", fontSize = 13.sp, fontWeight = FontWeight.Bold, color = c.muted) }
            Row(Modifier.horizontalScroll(h)) {
                sheet.people.forEach { p ->
                    Text(
                        if (p.isMe) "You" else p.name, fontSize = 13.sp, fontWeight = FontWeight.Bold,
                        color = if (p.isMe) c.accent else c.muted, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        textAlign = TextAlign.Center, modifier = Modifier.width(CELL_W).padding(horizontal = 2.dp),
                    )
                }
            }
        }
        HorizontalDivider(color = c.line)

        // items
        sheet.lines.forEachIndexed { i, l ->
            if (!l.isItem) return@forEachIndexed
            Row(verticalAlignment = Alignment.CenterVertically) {
                Left(i, l.name, Money.fmt(l.cents), warn = i in computed.unassigned)
                Row(Modifier.horizontalScroll(h)) {
                    sheet.people.forEachIndexed { pi, p ->
                        val w = l.shares[p.id] ?: 0.0
                        val on = w > 0
                        val shape = RoundedCornerShape(8.dp)
                        Box(Modifier.width(CELL_W).padding(3.dp)) {
                            Column(
                                Modifier
                                    .fillMaxWidth()
                                    .height(52.dp)
                                    .clip(shape)
                                    .background(if (on) c.accent.copy(alpha = 0.12f) else c.bg)
                                    .border(1.dp, if (on) c.accent else if (i in computed.unassigned) c.warn.copy(alpha = 0.6f) else c.fieldLine, shape)
                                    .combinedClickable(onClick = { onCell(i, p) }, onLongClick = { onHold(i, p) }),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.Center,
                            ) {
                                Text(weightLabel(w).ifEmpty { "+" }, fontWeight = FontWeight.Bold, fontSize = 15.sp, color = if (on) c.accent else c.muted)
                                val amt = computed.cell(i, pi)
                                if (amt != 0L) Text(Money.fmt(amt), fontSize = 11.sp, color = c.text)
                            }
                        }
                    }
                }
            }
            HorizontalDivider(color = c.line)
        }

        // tax, tip, fees, discounts: split by what each person had
        sheet.lines.forEachIndexed { i, l ->
            if (l.isItem) return@forEachIndexed
            Row(verticalAlignment = Alignment.CenterVertically) {
                Left(i, l.name.ifBlank { LineKind.label(l.kind) }, Money.fmt(l.cents))
                Row(Modifier.horizontalScroll(h)) {
                    sheet.people.forEachIndexed { pi, _ ->
                        val amt = computed.cell(i, pi)
                        Text(
                            if (amt != 0L) Money.fmt(amt) else "", fontSize = 13.sp, color = c.muted,
                            textAlign = TextAlign.Center, modifier = Modifier.width(CELL_W),
                        )
                    }
                }
            }
            HorizontalDivider(color = c.line)
        }

        // totals
        Row(verticalAlignment = Alignment.CenterVertically) {
            Left(null, "Total", Money.fmt(computed.total), bold = true)
            Row(Modifier.horizontalScroll(h)) {
                sheet.people.forEach { p ->
                    Text(
                        Money.fmt(computed.totalFor(p.id)), fontSize = 14.sp, fontWeight = FontWeight.Bold,
                        color = if (p.isMe) c.accent else c.text, textAlign = TextAlign.Center, modifier = Modifier.width(CELL_W),
                    )
                }
            }
        }
        HorizontalDivider(color = c.line)
    }
}

@Composable
private fun LineDialog(line: SplitLine, people: List<SplitPerson>, onSave: (SplitLine) -> Unit, onDelete: () -> Unit, onDismiss: () -> Unit) {
    var name by remember(line) { mutableStateOf(line.name) }
    var price by remember(line) { mutableStateOf(if (line.cents == 0L) "" else Money.plain(Math.abs(line.cents))) }
    var shareAll by remember(line) { mutableStateOf(false) }
    val cents = parseMoney(price)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (line.isItem) "Item" else LineKind.label(line.kind)) },
        text = {
            Column {
                OutlinedTextField(name, { if (it.length <= 120) name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    price, { price = it }, label = { Text("Price") }, singleLine = true, isError = cents == null,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (line.isItem && people.size > 1) {
                    TextButton(onClick = { shareAll = !shareAll }) {
                        Text(if (shareAll) "✓ Everyone shares this" else "Everyone shares this")
                    }
                }
                TextButton(onClick = onDelete) { Text("Delete line", color = LocalArtha.current.neg) }
            }
        },
        confirmButton = {
            TextButton(enabled = cents != null, onClick = {
                val v = cents ?: 0L
                val shares = if (shareAll) people.associate { it.id to 1.0 } else line.shares
                onSave(line.copy(name = name.trim(), cents = if (line.kind == LineKind.DISCOUNT) -Math.abs(v) else v, shares = shares))
            }) { Text("Done") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@Composable
private fun WeightDialog(item: String, person: String, current: Double, onPick: (Double) -> Unit, onDismiss: () -> Unit) {
    var text by remember { mutableStateOf(if (current > 0) weightLabel(current).removeSuffix("×") else "") }
    val value = text.replace(',', '.').trim().toDoubleOrNull()
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Shares for $person") },
        text = {
            Column {
                Text("How much of “${item.ifBlank { "this item" }}” for $person? 1 is one share, 2 is twice as much.", fontSize = 14.sp)
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(0.5 to "½", 1.0 to "1×", 2.0 to "2×", 3.0 to "3×").forEach { (w, label) ->
                        OutlinedButton(onClick = { onPick(w) }) { Text(label) }
                    }
                }
                Spacer(Modifier.height(8.dp))
                OutlinedTextField(
                    text, { text = it }, label = { Text("Other") }, singleLine = true,
                    isError = text.isNotBlank() && (value == null || value < 0),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                )
            }
        },
        confirmButton = {
            TextButton(enabled = value != null && value >= 0, onClick = { onPick(value ?: 0.0) }) { Text("Set") }
        },
        dismissButton = {
            Row {
                TextButton(onClick = { onPick(0.0) }) { Text("None") }
                TextButton(onClick = onDismiss) { Text("Cancel") }
            }
        },
    )
}

/**
 * Type a name: people you've split with before come up first (most used
 * first), then matching phone contacts, then "Add" for a new name.
 */
@Composable
private fun AddPeople(onSheet: List<SplitPerson>, onAdd: (String) -> Unit) {
    val model = LocalModel.current
    val c = LocalArtha.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var typed by remember { mutableStateOf("") }
    var focused by remember { mutableStateOf(false) }
    var known by remember { mutableStateOf<List<KnownPerson>>(emptyList()) }
    var contacts by remember { mutableStateOf<List<String>>(emptyList()) }
    var contactsOk by remember { mutableStateOf(canReadContacts(context)) }
    var refresh by remember { mutableIntStateOf(0) }
    val askContacts = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> contactsOk = ok }

    LaunchedEffect(typed, focused, contactsOk, refresh) {
        if (!focused && typed.isBlank()) {
            known = emptyList(); contacts = emptyList(); return@LaunchedEffect
        }
        delay(150)
        known = runCatching { model.api.people(typed) }.getOrDefault(emptyList())
        contacts = if (contactsOk) searchContacts(context, typed) else emptyList()
    }

    fun taken(name: String) = onSheet.any { it.name.equals(name.trim(), ignoreCase = true) }
    fun add(name: String) {
        onAdd(name)
        typed = ""
        refresh++
    }

    val shownKnown = known.filter { !taken(it.name) }
    val shownContacts = contacts.filter { n -> !taken(n) && shownKnown.none { it.name.equals(n, true) } }
    val exact = (shownKnown.map { it.name } + shownContacts).any { it.equals(typed.trim(), true) }

    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
        OutlinedTextField(
            value = typed,
            onValueChange = { if (it.length <= 60) typed = it },
            label = { Text("Add someone") },
            placeholder = { Text("Type a name") },
            singleLine = true,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = {
                // Done takes an exact match, else the only suggestion, else what you typed.
                val all = shownKnown.map { it.name } + shownContacts
                val pick = all.firstOrNull { it.equals(typed.trim(), true) } ?: all.singleOrNull() ?: typed
                if (pick.isNotBlank()) add(pick)
            }),
            modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused },
        )
        shownKnown.forEach { k ->
            Row(Modifier.fillMaxWidth().clickable { add(k.name) }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(k.name, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = c.text, modifier = Modifier.weight(1f))
                Text(if (k.uses == 1) "once" else "${k.uses} times", fontSize = 13.sp, color = c.muted)
                TextButton(onClick = {
                    scope.launch { runCatching { model.api.forgetPerson(k.id) }; refresh++ }
                }) { Text("×", color = c.muted, fontSize = 18.sp) }
            }
        }
        if (shownContacts.isNotEmpty()) {
            Text("From your contacts", fontSize = 13.sp, color = c.muted, modifier = Modifier.padding(top = 6.dp))
            shownContacts.forEach { n ->
                Row(Modifier.fillMaxWidth().clickable { add(n) }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(n, fontSize = 16.sp, color = c.text, modifier = Modifier.weight(1f))
                    Text("Add", color = c.accent)
                }
            }
        }
        if (typed.isNotBlank() && !exact && !taken(typed)) {
            Row(Modifier.fillMaxWidth().clickable { add(typed) }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Add “${typed.trim()}”", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = c.accent)
            }
        }
        if (!contactsOk) {
            TextButton(onClick = { askContacts.launch(Manifest.permission.READ_CONTACTS) }) {
                Text("Suggest names from my contacts")
            }
        }
    }
}
