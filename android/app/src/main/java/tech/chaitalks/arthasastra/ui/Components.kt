package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import tech.chaitalks.arthasastra.R
import tech.chaitalks.arthasastra.data.Money
import tech.chaitalks.arthasastra.data.parseColor

fun hexColor(hex: String): Color = Color(parseColor(hex))

/** [text], or *** while amounts are hidden. */
@Composable
fun masked(text: String): String = if (LocalModel.current.amountsHidden) Money.HIDDEN else text

/** Red for a negative amount, unless amounts are hidden (red would give it away). */
@Composable
fun signColor(cents: Long): Color {
    val c = LocalArtha.current
    return if (cents < 0 && !LocalModel.current.amountsHidden) c.neg else c.text
}

/** Tapping hides or shows amounts everywhere. */
@Composable
fun Modifier.togglesAmounts(): Modifier {
    val model = LocalModel.current
    return clickable(onClickLabel = if (model.amountsHidden) "Show amounts" else "Hide amounts") { model.toggleAmounts() }
}

/** Top bar of a tab: title on the left, optional content on the right. */
@Composable
fun Header(title: String, trailing: @Composable RowScope.() -> Unit = {}) {
    val c = LocalArtha.current
    Column {
        Row(
            Modifier.fillMaxWidth().height(53.dp).padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = c.text, modifier = Modifier.weight(1f))
            trailing()
        }
        HorizontalDivider(color = c.line)
    }
}

/** Top bar of a pushed screen, with a back arrow. */
@Composable
fun BackHeader(title: String, onBack: () -> Unit, trailing: @Composable RowScope.() -> Unit = {}) {
    val c = LocalArtha.current
    Column {
        Row(Modifier.fillMaxWidth().height(53.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onBack) {
                Icon(painterResource(R.drawable.ic_back), contentDescription = "Back", tint = c.text)
            }
            Text(
                title, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = c.text,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 8.dp),
            )
            trailing()
        }
        HorizontalDivider(color = c.line)
    }
}

@Composable
fun SectionTitle(text: String, trailing: String? = null) {
    val c = LocalArtha.current
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 8.dp), verticalAlignment = Alignment.Bottom) {
        Text(text, fontSize = 20.sp, fontWeight = FontWeight.ExtraBold, color = c.text, modifier = Modifier.weight(1f))
        if (trailing != null) Text(trailing, fontSize = 15.sp, color = c.muted)
    }
}

@Composable
fun Dot(color: Color, size: Dp = 10.dp) {
    Box(Modifier.size(size).clip(CircleShape).background(color))
}

/** A transaction amount: money in is green with a plus. */
@Composable
fun Amount(cents: Long, modifier: Modifier = Modifier, bold: Boolean = true, size: Int = 15) {
    val c = LocalArtha.current
    val (text, isIn) = Money.signed(cents)
    Text(
        text, modifier = modifier, fontSize = size.sp,
        fontWeight = if (bold) FontWeight.Bold else FontWeight.Normal,
        color = if (isIn) c.pos else c.text,
    )
}

@Composable
fun Tag(text: String, color: Color = LocalArtha.current.muted) {
    Text(
        text,
        fontSize = 12.sp,
        color = color,
        modifier = Modifier
            .clip(RoundedCornerShape(4.dp))
            .background(LocalArtha.current.track)
            .padding(horizontal = 6.dp, vertical = 1.dp),
    )
}

/** A horizontal bar like the website's category bars. */
@Composable
fun Bar(fraction: Float, color: Color, modifier: Modifier = Modifier) {
    val c = LocalArtha.current
    Box(modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)).background(c.track)) {
        Box(Modifier.fillMaxWidth(fraction.coerceIn(0f, 1f)).height(6.dp).clip(RoundedCornerShape(3.dp)).background(color))
    }
}

/** A tappable list row with a divider under it. */
@Composable
fun ListRow(onClick: (() -> Unit)? = null, content: @Composable RowScope.() -> Unit) {
    val c = LocalArtha.current
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
        HorizontalDivider(color = c.line)
    }
}

/** Two lines of text that take the remaining width of a row. */
@Composable
fun RowScope.TwoLines(title: String, subtitle: String?, dim: Boolean = false) {
    val c = LocalArtha.current
    Column(Modifier.weight(1f)) {
        Text(title, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = if (dim) c.muted else c.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (!subtitle.isNullOrBlank()) {
            Text(subtitle, fontSize = 13.sp, color = c.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
fun Banner(text: String, color: Color = LocalArtha.current.warn) {
    Text(
        text, color = color, fontSize = 14.sp,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(LocalArtha.current.track)
            .padding(12.dp),
    )
}

@Composable
fun Centered(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp), contentAlignment = Alignment.Center) {
        content()
    }
}

@Composable
fun ErrorView(message: String, onRetry: () -> Unit) {
    val c = LocalArtha.current
    Centered {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Spacer(Modifier.height(80.dp))
            Text(message, color = c.muted, fontSize = 15.sp)
            Spacer(Modifier.height(16.dp))
            OutlinedButton(onClick = onRetry) { Text("Try again") }
        }
    }
}

@Composable
fun EmptyView(message: String) {
    Text(message, color = LocalArtha.current.muted, fontSize = 15.sp, modifier = Modifier.padding(16.dp))
}

/**
 * Shows a loader's data with pull-to-refresh; a spinner while the first load
 * runs, and an error with a retry button if it fails.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun <T> LoaderBox(loader: Loader<T>, content: @Composable (T) -> Unit) {
    PullToRefreshBox(
        isRefreshing = loader.loading && loader.data != null,
        onRefresh = { loader.refresh() },
        modifier = Modifier.fillMaxSize(),
    ) {
        val data = loader.data
        val error = loader.error
        when {
            data != null -> Column(Modifier.fillMaxSize()) {
                if (error != null) Banner(error, LocalArtha.current.neg)
                Box(Modifier.weight(1f)) { content(data) }
            }
            error != null -> ErrorView(error) { loader.refresh() }
            else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        }
    }
}
