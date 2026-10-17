package com.example.opennotes.ui.common

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.temporal.ChronoUnit

private val zone: ZoneId get() = ZoneId.systemDefault()

/** "17 October 2026 at 23:10" style, shown at the top of a note. */
fun formatFullDate(epochMillis: Long): String {
    val dateTime = Instant.ofEpochMilli(epochMillis).atZone(zone)
    val date = dateTime.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG))
    val time = dateTime.format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))
    return "$date at $time"
}

/** Short date for list rows: time today, weekday this week, otherwise a short date. */
fun formatListDate(epochMillis: Long, today: LocalDate = LocalDate.now(zone)): String {
    val dateTime = Instant.ofEpochMilli(epochMillis).atZone(zone)
    val date = dateTime.toLocalDate()
    val days = ChronoUnit.DAYS.between(date, today)
    return when {
        days == 0L -> dateTime.format(DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT))
        days == 1L -> "Yesterday"
        days in 2..6 -> dateTime.format(DateTimeFormatter.ofPattern("EEEE"))
        else -> dateTime.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT))
    }
}

/** Section header used when grouping notes by date, like Apple Notes. */
fun dateSection(epochMillis: Long, today: LocalDate = LocalDate.now(zone)): String {
    val date = Instant.ofEpochMilli(epochMillis).atZone(zone).toLocalDate()
    val days = ChronoUnit.DAYS.between(date, today)
    return when {
        days <= 0L -> "Today"
        days == 1L -> "Yesterday"
        days < 7 -> "Previous 7 Days"
        days < 30 -> "Previous 30 Days"
        date.year == today.year -> date.format(DateTimeFormatter.ofPattern("MMMM"))
        else -> date.year.toString()
    }
}
