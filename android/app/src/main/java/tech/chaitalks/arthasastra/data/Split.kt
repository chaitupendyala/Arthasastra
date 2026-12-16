package tech.chaitalks.arthasastra.data

import org.json.JSONArray
import org.json.JSONObject

/** Kinds of bill line. Items are shared by weight; the rest follow each person's items. */
object LineKind {
    const val ITEM = "item"
    const val TAX = "tax"
    const val TIP = "tip"
    const val FEE = "fee"
    const val DISCOUNT = "discount"

    val extras = listOf(TAX, TIP, FEE, DISCOUNT)

    fun label(kind: String) = when (kind) {
        TAX -> "Tax"
        TIP -> "Tip"
        FEE -> "Fee"
        DISCOUNT -> "Discount"
        else -> "Item"
    }
}

/** `"me"` is you; anyone else gets an id that's only unique on this sheet. */
data class SplitPerson(val id: String, val name: String) {
    val isMe get() = id == ME

    fun toJson(): JSONObject = JSONObject().put("id", id).put("name", name)

    companion object {
        const val ME = "me"
        fun from(o: JSONObject) = SplitPerson(o.getString("id"), o.optString("name"))

        /** Someone added by name. */
        fun named(name: String) = SplitPerson("p" + java.lang.Long.toString(System.nanoTime(), 36), name.trim().replace(Regex("\\s+"), " "))
    }
}

data class SplitLine(val kind: String, val name: String, val cents: Long, val shares: Map<String, Double> = emptyMap()) {
    val isItem get() = kind == LineKind.ITEM

    fun toJson(): JSONObject {
        val s = JSONObject()
        shares.forEach { (k, v) -> s.put(k, v) }
        return JSONObject().put("kind", kind).put("name", name).put("cents", cents).put("shares", s)
    }

    companion object {
        fun from(o: JSONObject): SplitLine {
            val s = o.optJSONObject("shares")
            val shares = s?.keys()?.asSequence()?.associateWith { s.getDouble(it) } ?: emptyMap()
            return SplitLine(o.getString("kind"), o.optString("name"), o.getLong("cents"), shares)
        }
    }
}

data class Sheet(val description: String, val people: List<SplitPerson>, val lines: List<SplitLine>) {
    fun toJson(): JSONObject = JSONObject()
        .put("description", description)
        .put("people", JSONArray(people.map { it.toJson() }))
        .put("lines", JSONArray(lines.map { it.toJson() }))

    companion object {
        fun from(o: JSONObject) = Sheet(
            o.optString("description"),
            o.getJSONArray("people").objects().map(SplitPerson::from),
            o.getJSONArray("lines").objects().map(SplitLine::from),
        )
    }
}

data class PersonTotal(val id: String, val name: String, val items: Long, val tax: Long, val tip: Long, val other: Long, val total: Long) {
    companion object {
        fun from(o: JSONObject) = PersonTotal(
            o.getString("id"), o.optString("name"), o.getLong("items"), o.getLong("tax"),
            o.getLong("tip"), o.getLong("other"), o.getLong("total"),
        )
    }
}

/** Everyone's share, worked out by the server. */
data class Computed(
    val total: Long,
    val people: List<PersonTotal>,
    /** Per line, per person (sheet order). */
    val cells: List<List<Long>>,
    val unassigned: Set<Int>,
    val myShare: Long,
    val problems: List<String>,
) {
    val ready get() = problems.isEmpty()

    fun cell(line: Int, person: Int): Long = cells.getOrNull(line)?.getOrNull(person) ?: 0L

    fun totalFor(id: String): Long = people.firstOrNull { it.id == id }?.total ?: 0L

    companion object {
        fun from(o: JSONObject): Computed {
            val cells = o.getJSONArray("cells").let { rows ->
                (0 until rows.length()).map { i -> rows.getJSONArray(i).let { r -> (0 until r.length()).map { r.getLong(it) } } }
            }
            val un = o.getJSONArray("unassigned").let { a -> (0 until a.length()).map { a.getInt(it) }.toSet() }
            return Computed(
                total = o.getLong("total"),
                people = o.getJSONArray("people").objects().map(PersonTotal::from),
                cells = cells,
                unassigned = un,
                myShare = o.getLong("my_share"),
                problems = o.getJSONArray("problems").strings(),
            )
        }
    }
}

/** Someone you've split with before (suggested as you type, most used first). */
data class KnownPerson(val id: Long, val name: String, val uses: Int) {
    companion object {
        fun from(o: JSONObject) = KnownPerson(o.getLong("id"), o.getString("name"), o.optInt("uses"))
    }
}

/** One person's amount in a saved split, to copy into Splitwise. */
data class Owed(val id: String, val name: String, val cents: Long, val amount: String, val me: Boolean, val done: Boolean) {
    companion object {
        fun from(o: JSONObject) = Owed(
            o.getString("id"), o.getString("name"), o.getLong("cents"), o.getString("amount"),
            o.optBoolean("me"), o.optBoolean("done"),
        )
    }
}

/** Everyone's amount (you first) and the same as text to paste anywhere. */
data class Breakdown(val people: List<Owed>, val shareText: String) {
    companion object {
        fun from(o: JSONObject) = Breakdown(o.getJSONArray("people").objects().map(Owed::from), o.getString("share_text"))
    }
}

data class SavedSplit(val myShare: Long, val total: Long, val unsavedChanges: Boolean, val breakdown: Breakdown?)

/** Everything the split screen shows (`GET /api/v1/transactions/{id}/split`). */
data class SplitData(
    val txnId: Long,
    val title: String,
    val date: String,
    val amount: Long,
    val pending: Boolean,
    /** `local` (read on the Pi) or `claude`. */
    val parser: String,
    val sheet: Sheet,
    val computed: Computed,
    val hasReceipt: Boolean,
    val saved: SavedSplit?,
    val notes: List<String>,
) {
    companion object {
        fun from(o: JSONObject): SplitData {
            val t = o.getJSONObject("transaction")
            val saved = o.optJSONObject("saved")?.let {
                SavedSplit(it.optLong("my_share_cents"), it.optLong("total_cents"), it.optBoolean("unsaved_changes"), it.optJSONObject("breakdown")?.let(Breakdown::from))
            }
            return SplitData(
                txnId = t.getLong("id"),
                title = t.str("merchant") ?: t.getString("name"),
                date = t.getString("date"),
                amount = t.getLong("amount_cents"),
                pending = t.getBoolean("pending"),
                parser = o.getString("parser"),
                sheet = Sheet.from(o.getJSONObject("sheet")),
                computed = Computed.from(o.getJSONObject("computed")),
                hasReceipt = !o.isNull("receipt"),
                saved = saved,
                notes = o.optJSONArray("notes")?.strings() ?: emptyList(),
            )
        }
    }
}

/** A split on the transaction screen (null on the transaction when there is none). */
data class TxnSplit(val myShare: Long?, val total: Long?, val breakdown: Breakdown?) {
    val saved get() = myShare != null

    companion object {
        fun from(o: JSONObject?) = o?.let { TxnSplit(it.long("my_share_cents"), it.long("total_cents"), it.optJSONObject("breakdown")?.let(Breakdown::from)) }
    }
}
