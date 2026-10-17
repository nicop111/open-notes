package com.example.opennotes.core.model

import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

/** Random UUIDv4 string. Used for every entity so ids can be created offline on any device. */
@OptIn(ExperimentalUuidApi::class)
fun newId(): String = Uuid.random().toString()
