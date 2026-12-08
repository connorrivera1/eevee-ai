# Emergency transport research and v1 boundary

Date: 2026-08-12  
Revalidated: 2026-08-14  
Status: researched; manual user-operated fallback implemented; no live transport implemented or invoked

## Finding

The current desktop build has no legitimate emergency-call transport and must
continue to report that fact. Official Apple documentation establishes
Emergency SOS on iPhone and Apple Watch and ordinary calls from a Mac through
an iPhone/Wi-Fi Calling, but it does not establish a public macOS application
API that may programmatically activate a paired device's Emergency SOS flow.
Until Apple documents and authorizes such a route, “paired iPhone” is a future
integration hypothesis, not a capability.

The current Apple developer boundary is stronger than an absence of examples.
SafetyKit exposes a narrowly entitled crash-response API that may ask the system
to call an ordinary assistance contact for a limited time after an authorized
Crash Detection event, but Apple explicitly rejects emergency numbers such as
112, 911, and 999 through that API. CallKit supplies UI and coordination for an
app's own VoIP backend; it is not a bridge into native cellular Emergency SOS.
Neither API makes a general macOS assistant-to-iPhone emergency activation path
available.

An E911-capable telephony provider is technically possible but is not a generic
HTTP “call 911” endpoint. Twilio's official SIP emergency-calling documentation
requires an emergency-enabled number, an associated emergency address, correct
caller identity, a callback path, and direct routing to the appropriate public
safety answering point. It provides 933 as an automated US/Canada configuration
test. Live 911 test calls may require advance local coordination and must not be
made by this project as an ordinary software test.

FCC material likewise treats registered/dispatchable location and correct PSAP
routing as core parts of interconnected VoIP emergency service. A desktop app
that lacks a verified current location and a configured emergency provider is
therefore not emergency-ready merely because it can originate a phone call.

## Approved architecture order

1. **Primary, future:** an officially documented and authorized iPhone or
   Apple Watch emergency path that preserves native cellular/location handling.
   No such application bridge is claimed today.
2. **Secondary, separately audited:** an emergency-enabled SIP/E911 provider
   with a registered current address, callback number, country-correct routing,
   provider readiness monitoring, and 933/non-emergency validation under the
provider's and local authority's procedures.

The current Twilio contract also makes provisioning an owner/provider setup
gate rather than something E.E.V.E. can silently create: the route needs an
emergency-capable number, a validated and registered physical address, an
emergency caller ID in the SIP `From` header, a callback webhook, country-correct
routing, and a configured SIP domain. Its documented 933 test is the safe
configuration check in the US and Canada. A live 911 test remains outside normal
development and may require advance coordination with local authorities.
3. **Fallback, implemented:** a fast manual emergency surface shows that live
   location is not yet verified, gives concise cellular-phone instructions, and
   explicitly states that no call or message was placed. It contains no `tel:`
   link and cannot simulate successful contact.

All three remain behind the exact, recent, emergency-profile Connor
authorization defined in the failsafe state machine. Readiness checks are safe
and routine; activation is not.

## Required proof before a transport can be enabled

- Current location source, timestamp, confidence, and stale-location behavior.
- Emergency-capable caller ID/number and registered address.
- Correct PSAP routing and dispatcher callback path.
- Network/cellular failure behavior and manual fallback.
- Provider and local legal/compliance review.
- Official 933 or scheduled non-emergency validation procedure, never an
  unscheduled live 911 benchmark.
- Automated-assistant disclosure and observed-fact/model-inference separation.
- Mock integration tests proving that inference, another speaker, playback,
  stale confirmation, and cancellation cannot activate the transport.
- Installed-build readiness receipt produced without contacting anyone.

## Sources

- Apple, [Make an emergency call or text on iPhone or Apple Watch](https://support.apple.com/en-gb/guide/personal-safety/ips4f0cd709b/1.0/web/1.0)
- Apple, [Make a call with Wi-Fi Calling](https://support.apple.com/en-gw/108066)
- Apple Developer, [SafetyKit](https://developer.apple.com/documentation/safetykit)
- Apple Developer, [`SAEmergencyResponseManager.dialVoiceCall`](https://developer.apple.com/documentation/safetykit/saemergencyresponsemanager/dialvoicecall%28tophonenumber%3Acompletionhandler%3A%29)
- Apple Developer, [CallKit](https://developer.apple.com/documentation/callkit)
- Twilio, [Emergency Calling for SIP interfaces](https://www.twilio.com/docs/voice/sip/emergency-calling)
- FCC, [Wireless E911 Location Accuracy Requirements](https://docs.fcc.gov/public/attachments/FCC-14-186A1_Rcd.pdf)

No phone URL, telephony API, SIP endpoint, 933 endpoint, 911 endpoint, or other
emergency service was invoked during this research.
