// SPDX-License-Identifier: GPL-3.0-or-later
// Optional Aurora Combat attachment. Forward selected simulator combat logs
// to the wearer in bounded batches. See COMBAT.md.

integer listener;
integer COMBAT_LOG_CHANNEL = 2147483646;
string COMBAT_LOG_SOURCE = "45e0fcfa-2268-4490-a51c-3e51bdfe80d1";

key validKey(key id)
{
    if (id)
    {
        return id;
    }
    return NULL_KEY;
}

listenForCombat()
{
    if (listener)
    {
        llListenRemove(listener);
        listener = 0;
    }
    if (llGetAttached())
    {
        listener = llListen(COMBAT_LOG_CHANNEL, "", (key)COMBAT_LOG_SOURCE, "");
    }
}

default
{
    state_entry()
    {
        listenForCombat();
    }

    attach(key wearer)
    {
        listenForCombat();
    }

    changed(integer changes)
    {
        if (changes & CHANGED_OWNER)
        {
            llResetScript();
        }
    }

    listen(integer channel, string name, key sender, string message)
    {
        if (channel != COMBAT_LOG_CHANNEL || sender != (key)COMBAT_LOG_SOURCE
            || llJsonValueType(message, []) != JSON_ARRAY)
        {
            return;
        }
        list events = llJson2List(message);
        string batch = "";
        key wearer = llGetOwner();
        integer i;
        for (i = 0; i < llGetListLength(events); ++i)
        {
            string entryJson = llList2String(events, i);
            string kind = llJsonGetValue(entryJson, ["event"]);
            key target = validKey((key)llJsonGetValue(entryJson, ["target"]));
            key actor = validKey((key)llJsonGetValue(entryJson, ["owner"]));
            if (actor == NULL_KEY)
            {
                actor = validKey((key)llJsonGetValue(entryJson, ["source"]));
            }
            if (target != NULL_KEY && actor != NULL_KEY
                && (kind == "DEATH" || (kind == "DAMAGE" && actor == wearer && target != wearer)))
            {
                if (kind == "DEATH" || llGetAgentSize(target) != ZERO_VECTOR)
                {
                    list fields = ["event", kind, "target", (string)target, "owner", (string)actor, "agent", 1];
                    if (llJsonValueType(entryJson, ["damage"]) == JSON_NUMBER)
                        fields += ["damage", (float)llJsonGetValue(entryJson, ["damage"])];
                    if (llJsonValueType(entryJson, ["type"]) == JSON_NUMBER)
                        fields += ["type", (integer)llJsonGetValue(entryJson, ["type"])];
                    string entry = llList2Json(JSON_OBJECT, fields);
                    if (llStringLength(batch) + llStringLength(entry) > 950)
                    {
                        llOwnerSay("ACCB|[" + batch + "]");
                        batch = "";
                    }
                    if (batch != "")
                    {
                        batch += ",";
                    }
                    batch += entry;
                }
            }
        }
        if (batch != "")
        {
            llOwnerSay("ACCB|[" + batch + "]");
        }
    }
}
