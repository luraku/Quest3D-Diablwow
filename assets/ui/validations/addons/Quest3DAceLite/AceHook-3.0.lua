-- AceHook-3.0 (reduit) : Hook, RawHook, SecureHook, HookScript, Unhook, UnhookAll, IsHooked.
local MAJOR, MINOR = "AceHook-3.0", 6
local AceHook = LibStub:NewLibrary(MAJOR, MINOR)
if not AceHook then return end
AceHook.embeds = AceHook.embeds or {}
AceHook.registry = AceHook.registry or setmetatable({}, { __index = function(tbl, key) tbl[key] = {} return tbl[key] end })
AceHook.handlers = AceHook.handlers or {}
AceHook.actives = AceHook.actives or {}
AceHook.scripts = AceHook.scripts or {}
AceHook.onceSecure = AceHook.onceSecure or {}

local function createHook(self, handler, orig, secure, failsafe)
	local uid
	local method = type(handler) == "string"
	if failsafe and not secure then
		uid = function(...)
			if AceHook.actives[uid] then
				if method then self[handler](self, ...) else handler(...) end
			end
			return orig(...)
		end
	elseif secure then
		uid = function(...)
			if AceHook.actives[uid] then
				if method then return self[handler](self, ...) else return handler(...) end
			end
		end
	else
		uid = function(...)
			if AceHook.actives[uid] then
				if method then return self[handler](self, ...) else return handler(...) end
			else
				return orig(...)
			end
		end
	end
	return uid
end

local function hook(self, obj, method, handler, script, secure, raw, forceSecure, usage)
	if not handler then handler = method end
	if obj and type(obj) ~= "table" then error(usage .. ": 'object' - nil or table expected got " .. type(obj), 3) end
	if type(method) ~= "string" then error(usage .. ": 'method' - string expected got " .. type(method), 3) end
	if type(handler) ~= "string" and type(handler) ~= "function" then error(usage .. ": 'handler' - nil, string, or function expected got " .. type(handler), 3) end
	if type(handler) == "string" and type(self[handler]) ~= "function" then error(usage .. ": 'handler' - Handler specified does not exist at self[handler]", 3) end
	if script and (not obj or not obj.GetScript or (obj.HasScript and not obj:HasScript(method))) then error(usage .. ": You can only hook a script on a frame object", 3) end
	local uid
	if obj then uid = AceHook.registry[self][obj] and AceHook.registry[self][obj][method] else uid = AceHook.registry[self][method] end
	if uid then
		if AceHook.actives[uid] then
			if AceHook.handlers[uid] == handler then AceHook.actives[uid] = true return end
			error(usage .. ": Attempting to rehook already active hook " .. method, 3)
		elseif AceHook.handlers[uid] == handler then
			AceHook.actives[uid] = true return
		end
	end
	local orig
	if script then orig = obj:GetScript(method) or function() end
	elseif obj then orig = obj[method]
	else orig = _G[method] end
	if not orig then error(usage .. ": Attempting to hook a non existing target", 3) end
	uid = createHook(self, handler, orig, secure, not (raw or secure))
	if obj then
		AceHook.registry[self][obj] = AceHook.registry[self][obj] or {}
		AceHook.registry[self][obj][method] = uid
		if not secure then obj[method] = uid end
	else
		AceHook.registry[self][method] = uid
		if not secure then _G[method] = uid end
	end
	if script then
		if not secure then obj:SetScript(method, uid) else obj:HookScript(method, uid) end
	elseif secure then
		if obj then hooksecurefunc(obj, method, uid) else hooksecurefunc(method, uid) end
	end
	AceHook.actives[uid], AceHook.handlers[uid], AceHook.scripts[uid] = true, handler, script and true or nil
end

function AceHook:Hook(object, method, handler, hookSecure)
	if type(object) == "string" then method, handler, hookSecure, object = object, method, handler, nil end
	hook(self, object, method, handler, false, false, false, hookSecure or false, "Usage: Hook([object], method, [handler], [hookSecure])")
end
function AceHook:RawHook(object, method, handler, hookSecure)
	if type(object) == "string" then method, handler, hookSecure, object = object, method, handler, nil end
	hook(self, object, method, handler, false, false, true, hookSecure or false, "Usage: RawHook([object], method, [handler], [hookSecure])")
end
function AceHook:SecureHook(object, method, handler)
	if type(object) == "string" then method, handler, object = object, method, nil end
	hook(self, object, method, handler, false, true, false, false, "Usage: SecureHook([object], method, [handler])")
end
function AceHook:HookScript(frame, script, handler)
	hook(self, frame, script, handler, true, false, false, false, "Usage: HookScript(object, method, [handler])")
end
function AceHook:SecureHookScript(frame, script, handler)
	hook(self, frame, script, handler, true, true, false, false, "Usage: SecureHookScript(object, method, [handler])")
end
function AceHook:Unhook(obj, method)
	if type(obj) == "string" then method, obj = obj, nil end
	local uid
	if obj then uid = AceHook.registry[self][obj] and AceHook.registry[self][obj][method] else uid = AceHook.registry[self][method] end
	if not uid or not AceHook.actives[uid] then return false end
	AceHook.actives[uid], AceHook.handlers[uid] = nil, nil
	if obj then
		AceHook.registry[self][obj][method] = nil
		if not next(AceHook.registry[self][obj]) then AceHook.registry[self][obj] = nil end
		if AceHook.scripts[uid] and obj:GetScript(method) == uid then obj:SetScript(method, nil) AceHook.scripts[uid] = nil
		elseif obj[method] == uid then obj[method] = nil end
	else
		AceHook.registry[self][method] = nil
		if _G[method] == uid then _G[method] = nil end
	end
	return true
end
function AceHook:UnhookAll()
	for key, value in pairs(AceHook.registry[self]) do
		if type(key) == "table" then for method in pairs(value) do self:Unhook(key, method) end
		else self:Unhook(key) end
	end
end
function AceHook:IsHooked(obj, method)
	if type(obj) == "string" then
		if AceHook.registry[self][obj] and AceHook.actives[AceHook.registry[self][obj]] then return true, AceHook.handlers[AceHook.registry[self][obj]] end
	else
		if AceHook.registry[self][obj] and AceHook.registry[self][obj][method] and AceHook.actives[AceHook.registry[self][obj][method]] then
			return true, AceHook.handlers[AceHook.registry[self][obj][method]]
		end
	end
	return false, nil
end
local mixins = { "Hook", "RawHook", "SecureHook", "HookScript", "SecureHookScript", "Unhook", "UnhookAll", "IsHooked" }
function AceHook:Embed(target)
	for _, v in pairs(mixins) do target[v] = self[v] end
	self.embeds[target] = true
	return target
end
function AceHook:OnEmbedDisable(target) target:UnhookAll() end
for addon in pairs(AceHook.embeds) do AceHook:Embed(addon) end
