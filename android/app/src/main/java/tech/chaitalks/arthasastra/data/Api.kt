package tech.chaitalks.arthasastra.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/** `code` is the HTTP status, or 0 when the Pi could not be reached at all. */
class ApiException(val code: Int, message: String) : Exception(message)

/** Talks to the Pi's `/api/v1` endpoints. Every call runs off the main thread. */
class Api(private val session: Session) {

    /** Whether the server at [server] still needs its account created. */
    suspend fun status(server: String): ServerStatus {
        val o = JSONObject(request("GET", "/api/v1/status", null, auth = false, base = Session.normalizeServer(server)))
        return ServerStatus(o.getBoolean("setup_required"), o.optString("version"))
    }

    suspend fun login(server: String, username: String, password: String): SignIn =
        signIn("/api/v1/login", server, username, password)

    /** First run: creates the server's only account. */
    suspend fun setup(server: String, username: String, password: String): SignIn =
        signIn("/api/v1/setup", server, username, password)

    private suspend fun signIn(path: String, server: String, username: String, password: String): SignIn {
        val body = JSONObject().put("username", username.trim()).put("password", password)
        val o = JSONObject(request("POST", path, body, auth = false, base = Session.normalizeServer(server)))
        return SignIn(o.getString("token"), o.optString("username", username.trim()))
    }

    suspend fun me(): String = obj("/api/v1/me").getString("username")

    suspend fun logout() {
        runCatching { request("POST", "/api/v1/logout", null) }
    }

    suspend fun summary(month: String? = null): Summary =
        Summary.from(obj("/api/v1/summary" + (month?.let { "?month=$it" } ?: "")))

    suspend fun widget(): WidgetData = WidgetData.from(obj("/api/v1/widget"))

    /** Everything the charts draw. */
    suspend fun trends(): Trends = Trends.from(obj("/api/v1/trends"))

    /** Every spending category with its limit and this month's progress. */
    suspend fun budgets(month: String? = null): Budgets =
        Budgets.from(obj("/api/v1/budgets" + (month?.let { "?month=$it" } ?: "")))

    /** Sets a category's monthly limit from this month on; a blank [limit] removes it. */
    suspend fun saveBudget(categoryId: Long, limit: String?, rollover: Boolean): Budgets {
        val body = JSONObject()
            .put("limit", limit?.trim()?.takeIf { it.isNotEmpty() } ?: JSONObject.NULL)
            .put("rollover", rollover)
        return Budgets.from(JSONObject(request("POST", "/api/v1/budgets/$categoryId", body)))
    }

    suspend fun categories(): List<Category> = arr("/api/v1/categories").objects().map(Category::from)

    suspend fun transactions(filter: TxnFilter, page: Int): TxnPage {
        val q = filter.query() + listOf("page" to page.toString())
        val qs = q.joinToString("&") { (k, v) -> "$k=${URLEncoder.encode(v, "UTF-8")}" }
        return TxnPage.from(obj("/api/v1/transactions?$qs"))
    }

    suspend fun transaction(id: Long): TxnDetail = TxnDetail.from(obj("/api/v1/transactions/$id"))

    /** Returns how many other transactions a new rule recategorised. */
    suspend fun saveTransaction(id: Long, categoryId: Long, note: String, hidden: Boolean, makeRule: Boolean): Int {
        val body = JSONObject()
            .put("category_id", categoryId)
            .put("note", note)
            .put("hidden", hidden)
            .put("make_rule", makeRule)
        return JSONObject(request("POST", "/api/v1/transactions/$id", body)).optInt("rule_updated", 0)
    }

    // ------------------------------------------------------------ bill splitting

    suspend fun split(id: Long): SplitData = SplitData.from(obj("/api/v1/transactions/$id/split"))

    /** People you've split with whose name matches [q]; the most used when [q] is blank. */
    suspend fun people(q: String, limit: Int = 6): List<KnownPerson> =
        obj("/api/v1/people?limit=$limit&q=${URLEncoder.encode(q, "UTF-8")}").getJSONArray("people").objects().map(KnownPerson::from)

    suspend fun forgetPerson(id: Long) {
        request("DELETE", "/api/v1/people/$id", null)
    }

    /** Ticks someone off as entered in Splitwise. */
    suspend fun splitDone(id: Long, person: String, done: Boolean): Breakdown {
        val body = JSONObject().put("person", person).put("done", done)
        return Breakdown.from(JSONObject(request("POST", "/api/v1/transactions/$id/split/done", body)))
    }

    /** Uploads a bill (JPEG or PDF) and has the Pi read it into lines. */
    suspend fun uploadReceipt(id: Long, bytes: ByteArray, contentType: String): SplitData =
        SplitData.from(
            JSONObject(
                request(
                    "POST", "/api/v1/transactions/$id/receipt", null,
                    raw = bytes, rawType = contentType, readTimeoutMs = 180_000,
                ),
            ),
        )

    /** Keeps an edited sheet as a draft; returns everyone's new shares. */
    suspend fun splitDraft(id: Long, sheet: Sheet): Computed {
        val body = JSONObject().put("sheet", sheet.toJson())
        return Computed.from(JSONObject(request("POST", "/api/v1/transactions/$id/split/draft", body)).getJSONObject("computed"))
    }

    /** Saves the split: only your share counts from now on. */
    suspend fun saveSplit(id: Long, sheet: Sheet): SplitData {
        val body = JSONObject().put("sheet", sheet.toJson())
        return SplitData.from(JSONObject(request("POST", "/api/v1/transactions/$id/split", body, readTimeoutMs = 60_000)))
    }

    suspend fun deleteSplit(id: Long) {
        request("DELETE", "/api/v1/transactions/$id/split", null, readTimeoutMs = 60_000)
    }

    suspend fun accounts(): AccountsData = AccountsData.from(obj("/api/v1/accounts"))

    suspend fun account(id: Long): AccountDetail = AccountDetail.from(obj("/api/v1/accounts/$id"))

    suspend fun createAccount(name: String, type: String, balance: String): Long {
        val body = JSONObject().put("name", name).put("account_type", type).put("balance", balance)
        return JSONObject(request("POST", "/api/v1/accounts", body)).getLong("id")
    }

    suspend fun saveAccount(id: Long, name: String?, balance: String?, hidden: Boolean) {
        val body = JSONObject().put("hidden", hidden)
        if (name != null) body.put("name", name)
        if (balance != null) body.put("balance", balance)
        request("POST", "/api/v1/accounts/$id", body)
    }

    suspend fun deleteAccount(id: Long) {
        request("DELETE", "/api/v1/accounts/$id", null)
    }

    suspend fun digests(): DigestList = DigestList.from(obj("/api/v1/digests"))

    suspend fun digest(id: Long): DigestDetail = DigestDetail.from(obj("/api/v1/digests/$id"))

    suspend fun rules(): List<Rule> = arr("/api/v1/rules").objects().map(Rule::from)

    suspend fun deleteRule(id: Long) {
        request("DELETE", "/api/v1/rules/$id", null)
    }

    suspend fun syncNow(): SyncResult =
        SyncResult.from(JSONObject(request("POST", "/api/v1/sync", null, readTimeoutMs = 180_000)))

    // ------------------------------------------------------------ plumbing

    private suspend fun obj(path: String) = JSONObject(request("GET", path, null))
    private suspend fun arr(path: String) = JSONArray(request("GET", path, null))

    private suspend fun request(
        method: String,
        path: String,
        body: JSONObject?,
        auth: Boolean = true,
        base: String = session.server,
        readTimeoutMs: Int = 30_000,
        raw: ByteArray? = null,
        rawType: String? = null,
    ): String = withContext(Dispatchers.IO) {
        val conn = try {
            URL(base + path).openConnection() as HttpURLConnection
        } catch (e: Exception) {
            throw ApiException(0, "That server address doesn't look right.")
        }
        try {
            conn.requestMethod = method
            conn.connectTimeout = 15_000
            conn.readTimeout = readTimeoutMs
            conn.instanceFollowRedirects = false
            conn.setRequestProperty("Accept", "application/json")
            if (auth) session.token?.let { conn.setRequestProperty("Authorization", "Bearer $it") }
            if (body != null) {
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json; charset=utf-8")
                conn.outputStream.use { it.write(body.toString().toByteArray(Charsets.UTF_8)) }
            } else if (raw != null) {
                conn.doOutput = true
                conn.setFixedLengthStreamingMode(raw.size)
                conn.setRequestProperty("Content-Type", rawType ?: "application/octet-stream")
                conn.outputStream.use { it.write(raw) }
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() } ?: ""
            if (code !in 200..299) {
                val msg = runCatching { JSONObject(text).getString("error") }.getOrNull()
                    ?: when (code) {
                        401 -> "Signed out. Sign in again."
                        else -> text.ifBlank { "The Pi answered with HTTP $code." }
                    }
                throw ApiException(code, msg)
            }
            text
        } catch (e: IOException) {
            throw ApiException(0, "Can't reach your Pi. Check that Tailscale is connected.")
        } finally {
            conn.disconnect()
        }
    }
}

internal fun JSONArray.objects(): List<JSONObject> = (0 until length()).map { getJSONObject(it) }
internal fun JSONArray.strings(): List<String> = (0 until length()).map { getString(it) }
internal fun JSONObject.str(key: String): String? = if (isNull(key)) null else optString(key)
internal fun JSONObject.long(key: String): Long? = if (isNull(key)) null else optLong(key)
