-- A tweening library, as an application ships it.
--
-- The twin of `sau/tween.sau`, which is `core/Tween.sau` from saule-uikit:
-- twenty-two easing curves, the names for them, and the `Tween` every
-- animated widget steps once a frame. Written the way Lua writes it. The
-- static functions are a table of functions, the enum is integer constants,
-- the class is a metatable, and `match` over the enum is an if-chain, as in
-- `interp`.
--
-- The driver is a screen with 220 animations on it, every curve at ten
-- durations, stepped at 120 frames a second until the longest has ended,
-- over and over. A tween that has ended goes on being stepped and answers
-- 1.0, as it does under a controller that has not looked yet.
local EasingFunctions = {}

function EasingFunctions.linear(t)
	return t
end

function EasingFunctions.easeInQuad(t)
	return t * t
end

function EasingFunctions.easeOutQuad(t)
	return t * (2.0 - t)
end

function EasingFunctions.easeInOutQuad(t)
	if t < 0.5 then
		return 2.0 * t * t
	else
		return -1.0 + (4.0 - 2.0 * t) * t
	end
end

function EasingFunctions.easeInCubic(t)
	return t * t * t
end

function EasingFunctions.easeOutCubic(t)
	t = t - 1.0
	return t * t * t + 1.0
end

function EasingFunctions.easeInOutCubic(t)
	if t < 0.5 then
		return 4.0 * t * t * t
	else
		t = t - 1.0
		return 4.0 * t * t * t + 1.0
	end
end

function EasingFunctions.easeInQuart(t)
	return t * t * t * t
end

function EasingFunctions.easeOutQuart(t)
	t = t - 1.0
	return 1.0 - t * t * t * t
end

function EasingFunctions.easeInOutQuart(t)
	if t < 0.5 then
		return 8.0 * t * t * t * t
	else
		t = t - 1.0
		return 1.0 - 8.0 * t * t * t * t
	end
end

function EasingFunctions.easeInQuint(t)
	return t * t * t * t * t
end

function EasingFunctions.easeOutQuint(t)
	t = t - 1.0
	return t * t * t * t * t + 1.0
end

function EasingFunctions.easeInOutQuint(t)
	if t < 0.5 then
		return 16.0 * t * t * t * t * t
	else
		t = t - 1.0
		return 16.0 * t * t * t * t * t + 1.0
	end
end

function EasingFunctions.easeInSine(t)
	return 1.0 - math.cos(t * math.pi / 2.0)
end

function EasingFunctions.easeOutSine(t)
	return math.sin(t * math.pi / 2.0)
end

function EasingFunctions.easeInOutSine(t)
	return -(math.cos(math.pi * t) - 1.0) / 2.0
end

function EasingFunctions.easeInExpo(t)
	return t == 0.0 and 0.0 or 2.0 ^ (10.0 * (t - 1.0))
end

function EasingFunctions.easeOutExpo(t)
	return t == 1.0 and 1.0 or 1.0 - 2.0 ^ (-10.0 * t)
end

function EasingFunctions.easeInOutExpo(t)
	if t == 0.0 then
		return 0.0
	end
	if t == 1.0 then
		return 1.0
	end
	if t < 0.5 then
		return 2.0 ^ (20.0 * t - 10.0) / 2.0
	else
		return (2.0 - 2.0 ^ (-20.0 * t + 10.0)) / 2.0
	end
end

local c4 = 2.0 * math.pi / 3.0
local c5 = 2.0 * math.pi / 4.5

function EasingFunctions.easeInElastic(t)
	if t == 0.0 then
		return 0.0
	end
	if t == 1.0 then
		return 1.0
	end
	return -(2.0 ^ (10.0 * t - 10.0)) * math.sin((t * 10.0 - 10.75) * c4)
end

function EasingFunctions.easeOutElastic(t)
	if t == 0.0 then
		return 0.0
	end
	if t == 1.0 then
		return 1.0
	end
	return 2.0 ^ (-10.0 * t) * math.sin((t * 10.0 - 0.75) * c5) + 1.0
end

function EasingFunctions.easeInOutElastic(t)
	if t == 0.0 then
		return 0.0
	end
	if t == 1.0 then
		return 1.0
	end
	if t < 0.5 then
		return -(2.0 ^ (20.0 * t - 10.0) * math.sin((20.0 * t - 11.125) * c5)) / 2.0
	else
		return 2.0 ^ (-20.0 * t + 10.0) * math.sin((20.0 * t - 11.125) * c5) / 2.0 + 1.0
	end
end

local EasingTypes = {
	Linear = 1,
	InQuad = 2,
	InCubic = 3,
	InQuart = 4,
	InQuint = 5,
	InSine = 6,
	InExpo = 7,
	InElastic = 8,
	OutQuad = 9,
	OutCubic = 10,
	OutQuart = 11,
	OutQuint = 12,
	OutSine = 13,
	OutExpo = 14,
	OutElastic = 15,

	-- Ease in *and* out: slow at both ends, quickest in the middle. This is
	-- what a two-way UI transition wants — a knob sliding, a panel opening —
	-- because the curve reads the same run backwards as forwards.
	InOutQuad = 16,
	InOutCubic = 17,
	InOutQuart = 18,
	InOutQuint = 19,
	InOutSine = 20,
	InOutExpo = 21,
	InOutElastic = 22,
}

local Tween = {}
Tween.__index = Tween

function Tween.new(easingType)
	return setmetatable({
		running = false,
		ended = true,
		duration = 0.0,
		current = 0.0,
		easingType = easingType,
	}, Tween)
end

function Tween:start(duration)
	if duration == nil then
		self.duration = 0.0
	else
		self.duration = duration
	end

	self.ended = false
	self.running = true
	self.current = 0.0
end

function Tween:stop()
	self.current = self.duration
	self.ended = true
	self.running = false
end

function Tween:setEasingType(easingType)
	self.easingType = easingType
end

function Tween:step(dt)
	self.current = self.current + dt

	if self.current >= self.duration then
		self.ended = true
		self.running = false
		self.current = self.current - dt

		return 1.0
	end

	local x = self.current / self.duration

	local kind = self.easingType
	if kind == EasingTypes.Linear then
		return EasingFunctions.linear(x)
	elseif kind == EasingTypes.InQuad then
		return EasingFunctions.easeInQuad(x)
	elseif kind == EasingTypes.InCubic then
		return EasingFunctions.easeInCubic(x)
	elseif kind == EasingTypes.InQuart then
		return EasingFunctions.easeInQuart(x)
	elseif kind == EasingTypes.InQuint then
		return EasingFunctions.easeInQuint(x)
	elseif kind == EasingTypes.InSine then
		return EasingFunctions.easeInSine(x)
	elseif kind == EasingTypes.InExpo then
		return EasingFunctions.easeInExpo(x)
	elseif kind == EasingTypes.InElastic then
		return EasingFunctions.easeInElastic(x)
	elseif kind == EasingTypes.OutQuad then
		return EasingFunctions.easeOutQuad(x)
	elseif kind == EasingTypes.OutCubic then
		return EasingFunctions.easeOutCubic(x)
	elseif kind == EasingTypes.OutQuart then
		return EasingFunctions.easeOutQuart(x)
	elseif kind == EasingTypes.OutQuint then
		return EasingFunctions.easeOutQuint(x)
	elseif kind == EasingTypes.OutSine then
		return EasingFunctions.easeOutSine(x)
	elseif kind == EasingTypes.OutExpo then
		return EasingFunctions.easeOutExpo(x)
	elseif kind == EasingTypes.OutElastic then
		return EasingFunctions.easeOutElastic(x)
	elseif kind == EasingTypes.InOutQuad then
		return EasingFunctions.easeInOutQuad(x)
	elseif kind == EasingTypes.InOutCubic then
		return EasingFunctions.easeInOutCubic(x)
	elseif kind == EasingTypes.InOutQuart then
		return EasingFunctions.easeInOutQuart(x)
	elseif kind == EasingTypes.InOutQuint then
		return EasingFunctions.easeInOutQuint(x)
	elseif kind == EasingTypes.InOutSine then
		return EasingFunctions.easeInOutSine(x)
	elseif kind == EasingTypes.InOutExpo then
		return EasingFunctions.easeInOutExpo(x)
	elseif kind == EasingTypes.InOutElastic then
		return EasingFunctions.easeInOutElastic(x)
	end
end

local kinds = {
	EasingTypes.Linear,
	EasingTypes.InQuad,
	EasingTypes.InCubic,
	EasingTypes.InQuart,
	EasingTypes.InQuint,
	EasingTypes.InSine,
	EasingTypes.InExpo,
	EasingTypes.InElastic,
	EasingTypes.OutQuad,
	EasingTypes.OutCubic,
	EasingTypes.OutQuart,
	EasingTypes.OutQuint,
	EasingTypes.OutSine,
	EasingTypes.OutExpo,
	EasingTypes.OutElastic,
	EasingTypes.InOutQuad,
	EasingTypes.InOutCubic,
	EasingTypes.InOutQuart,
	EasingTypes.InOutQuint,
	EasingTypes.InOutSine,
	EasingTypes.InOutExpo,
	EasingTypes.InOutElastic,
}

local tweens = {}
local spans = {}
for length = 1, 10 do
	for _, kind in ipairs(kinds) do
		table.insert(tweens, Tween.new(kind))
		table.insert(spans, 0.1 * length)
	end
end

local count = #tweens
local dt = 1.0 / 120.0
local frames = 132
local total = 0.0

for pass = 1, 200 do
	for i = 1, count do
		local tween = tweens[i]
		-- Each pass every tween takes the next curve along, so each curve is
		-- run at every duration.
		tween:setEasingType(kinds[(i + pass) % #kinds + 1])
		tween:start(spans[i])
	end

	for frame = 1, frames do
		for i = 1, count do
			total = total + tweens[i]:step(dt)
		end
	end

	for i = 1, count do
		tweens[i]:stop()
	end
end

print(string.format("%.6f", total))
